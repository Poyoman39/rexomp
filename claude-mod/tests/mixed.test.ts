import { expect, test } from "claude-code/testing";
import { listOwners } from "../hooks/lib.ts";
import { ENV, SESSION, stubWorld, TRANSCRIPT } from "./harness.ts";

const CALL = { tool: "Agent", description: "Find bugs", prompt: "x", subagent_type: "Explore" } as const;
const TOLD = { REXOMP_SUBAGENTS: "1" };
const SUB = { ...ENV, REXOMP_ROLE: "sub", REXOMP_SUB: "s1", REXOMP_NATIVE_REFUSAL: "no nesting" };

test("Claude Code's own subagents stay on unless rexomp's replace them", async ($, on) => {
	const world = stubWorld(on, { env: { ...ENV, ...TOLD, REXOMP_ROLE: "master" } });
	expect((await $.tool.call(CALL)).deny).toBeUndefined();
	expect(world.calls).toHaveLength(1);
});

for (const [name, env] of [
	["an agent whose subagents are rexomp's only", { ...ENV, ...TOLD, REXOMP_ROLE: "ask", REXOMP_NATIVE_REFUSAL: "use coder" }],
	["a subagent", SUB],
] as const) {
	test(`${name} is refused Claude Code's own ones, with the reason`, async ($, on) => {
		const world = stubWorld(on, { env });
		expect((await $.tool.call(CALL)).deny).toBe(env.REXOMP_NATIVE_REFUSAL);
		expect(world.calls).toEqual([]);
	});
}

test("the types rexomp gave Claude Code stay on, with their own model and effort", async ($, on) => {
	const REXOMP_NATIVE_SUBAGENTS = JSON.stringify({ coder: { write: true, model: "opus" } });
	const world = stubWorld(on, { env: { ...ENV, REXOMP_ROLE: "ask", REXOMP_NATIVE_REFUSAL: "use coder", REXOMP_NATIVE_SUBAGENTS } });
	expect((await $.tool.call(CALL)).deny).toBe("use coder");
	expect((await $.tool.call({ tool: "Agent", description: "Fix", prompt: "x" })).deny).toBe("use coder");
	expect((await $.tool.call({ ...CALL, subagent_type: "coder", model: "haiku" })).deny).toBeUndefined();
	expect(world.calls).toHaveLength(1);
	expect(world.calls[0]).toMatchObject({ subagent_type: "coder", prompt: "x" });
	expect(world.calls[0]).not.toHaveProperty("model");
});

test("a subagent records its session as its own and never as its caller's", async ($, on) => {
	const world = stubWorld(on, { env: { ...SUB, REXOMP_SLUG: "w1" } });
	await $.session.start(SESSION);
	await world.clock.advance(5);
	const reports = world.runs.filter(([command]) => command === "_ext").map(([, method, params]) => [method, JSON.parse(params ?? "")]);
	expect(reports).toHaveLength(1);
	expect(reports[0]?.[0]).toBe("agent.report");
	expect(reports[0]?.[1]).toMatchObject({ role: "sub", sub: "s1", session: "main", transcript: TRANSCRIPT });
});

test("a subagent's background command opens no pane", async ($, on) => {
	const world = stubWorld(on, { env: SUB });
	await $.tool.call({ tool: "Bash", command: "npm run dev", run_in_background: true });
	expect(world.calls[0]?.command).toBe("npm run dev");
});

test("only an agent told of subagents delivers its block's inbox", async ($, on) => {
	const world = stubWorld(on, { role: "ask" });
	await $.session.start(SESSION);
	await world.clock.advance(5);
	expect(world.runs.filter(([command]) => command === "_inbox")).toEqual([]);

	const owners = (role: string, isCaller: boolean) => listOwners({ role, block: "b", slug: "w1", sub: "s1", isCaller });
	expect(owners("master", false)).toEqual([{}]);
	expect(owners("master", true)).toEqual([{}, { agent: "b" }]);
	expect(owners("ask", true)).toEqual([{ agent: "b" }]);
	expect(owners("rexomp_tab", true)).toEqual([{ tab: "w1" }]);
	expect(owners("sub", true)).toEqual([{ sub: "s1" }]);
});

test("the answers of an ask agent's subagents reach it", async ($, on) => {
	const world = stubWorld(on, {
		env: { ...ENV, ...TOLD, REXOMP_ROLE: "ask", REXOMP_INBOX_ON_OPEN: "deliver" },
		run: args => (args[1] === "claim" ? { stdout: JSON.stringify([{ id: "p1", text: "REXOMP-PING p1 sub" }]) } : undefined),
	});
	await $.session.start(SESSION);
	await world.clock.advance(5);
	expect(world.prompts).toEqual(["REXOMP-PING p1 sub"]);
	expect(world.runs).toContainEqual(["_inbox", "done", "p1"]);
});
