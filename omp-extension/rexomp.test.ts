import { expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, readdirSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

/** The extension reads its environment when it loads: each launch is a process of its own. `then` runs after
 * `session_start` and may set `out`. */
async function launch(env: Record<string, string>, then = "") {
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
		const held = [];
		let out = {};
		const { default: rexomp } = await import(${JSON.stringify(join(import.meta.dir, "rexomp.ts"))});
		rexomp({
			on: (event, handler) => (handlers[event] ??= []).push(handler),
			sendUserMessage: text => pings.push(text.split(" ")[1]),
			sendMessage: message => message.customType === "rexomp-ping" && held.push(message.content.split(" ")[1]),
		});
		let file = "/none.jsonl";
		let idle = true;
		let branch = [];
		const timers = [];
		const ctx = {
			agent: { kind: "main" },
			isIdle: () => idle,
			hasPendingMessages: () => false,
			setTimeout: fn => timers.push(fn),
			sessionManager: { getSessionId: () => "S", getSessionFile: () => file, getBranch: () => branch },
		};
		const fire = (event, data = {}, from = ctx) => (handlers[event] ?? []).forEach(handler => handler(data, from));
		const settle = () => timers.splice(0).forEach(fn => fn());
		const call = (toolName, input) => handlers.tool_call[0]({ toolName, input }, ctx) ?? null;
		const task = call("task", {});
		const service = call("bash", { name: "dev", command: "npm run dev" });
		for (const handler of handlers.session_start) handler({}, ctx);
		${then}
		console.log(JSON.stringify({ task, service: service !== null, pings, ...out }));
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

test("the types rexomp gave omp stay on when omp's own ones are off, whatever starts them", async () => {
	const env = { REXOMP_ROLE: "ask", REXOMP_NATIVE_REFUSAL: "use task", REXOMP_NATIVE_SUBAGENTS: '{"task":{"write":true,"model":"a/b"}}' };
	const { task, spawns } = await launch(
		env,
		`
		const spawn = (agent, patterns, from = ctx) => handlers.before_subagent_spawn[0]({ agent, patterns }, from)?.reason ?? null;
		const models = { known: "a/b", resolve(model) { return model === this.known ? {} : undefined; } };
		out = { spawns: [spawn("scout", []), spawn("task", ["a/b"]), spawn("task", ["a/b"], { ...ctx, models }), spawn("task", ["x"], { ...ctx, models })] };
	`,
	);
	expect(task).toBeNull();
	expect(spawns).toEqual(["use task", null, null, expect.stringContaining("omp has no model a/b")]);
});

const NEW = `
	fire("session_before_switch");
	file = "/new.jsonl";
	branch = [];
	fire("session_switch");
`;

test("a ping omp dropped with the old conversation is sent to the new one, once", async () => {
	const { sent } = await launch(
		{ REXOMP_ROLE: "master" },
		`
		${NEW}
		const early = [...pings];
		settle();
		fire("message_start", { message: { role: "user", content: [{ type: "text", text: "REXOMP-PING inbox item: t" }] } });
		${NEW}
		settle();
		out = { sent: { early, all: pings } };
	`,
	);
	expect(sent).toEqual({ early: ["inbox"], all: ["inbox", "inbox"] });
});

test("a ping held for the user's next message is held again in a new conversation, and kept in a fork", async () => {
	const { all } = await launch(
		{ REXOMP_ROLE: "master", REXOMP_INBOX_ON_OPEN: "hold" },
		`
		branch = [{ type: "custom_message", content: "REXOMP-PING inbox item: t" }];
		fire("session_branch");
		settle();
		const forked = held.length;
		branch.push({ type: "reset_boundary" });
		fire("session_clear");
		settle();
		out = { all: { forked, held, pings } };
	`,
	);
	expect(all).toEqual({ forked: 1, held: ["inbox", "inbox"], pings: [] });
});

test("the new conversation's transcript is recorded, and a subagent's is not", async () => {
	const { recorded } = await launch(
		{ REXOMP_ROLE: "master" },
		`
		const { createServer } = await import("node:net");
		process.env.REXOMP_SOCKET = process.env.REXOMP_STATE + "/s";
		const { promise, resolve } = Promise.withResolvers();
		let text = "";
		createServer(socket => socket.on("data", chunk => {
			text += chunk;
			const line = text.split("\\n").find(line => line.includes("master.register"));
			if (line) resolve(JSON.parse(line).params.session_file);
		})).listen(process.env.REXOMP_SOCKET);
		file = "/sub.jsonl";
		fire("session_switch", {}, { ...ctx, agent: { kind: "sub" } });
		${NEW}
		out = { recorded: await promise };
	`,
	);
	expect(recorded).toBe("/new.jsonl");
});
