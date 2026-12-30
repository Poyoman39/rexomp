import { expect, test } from "claude-code/testing";
import { endTurn, ENV, stubWorld } from "./harness.ts";

const AGENTS = [
	{ id: "a1", description: "Find auth bugs", type: "Explore" },
	{ id: "a2", description: "", type: "general-purpose" },
];

const open = (id: string, name: string, type = "Explore") => [
	...["pane", "open", "--kind", "agent", "--label", `Subagent: ${name}`, "--key", id, "--harness", "claude", "--type", type, "--"],
	...["/bin/rexomp", "view", `/sessions/main/subagents/agent-${id}.jsonl`, "--done-key", id],
];
const done = (id: string) => ["pane", "done", id];

test("each run of a subagent opens its pane once and ends it once", async ($, on) => {
	const world = stubWorld(on, { agents: AGENTS });
	await $.turn.start({ turnId: "t1", text: "", agentId: "a1" });
	await $.turn.start({ turnId: "t1", text: "", agentId: "a1" });
	await world.clock.settle();
	expect(world.panes()).toEqual([open("a1", "Find auth bugs")]);

	await $.turn.complete(endTurn("t1", "a1"));
	await $.turn.complete(endTurn("t1", "a1"));
	await world.clock.settle();
	expect(world.panes().slice(1)).toEqual([done("a1")]);

	await $.turn.start({ turnId: "t2", text: "go on", agentId: "a1" });
	await world.clock.settle();
	expect(world.panes().slice(2)).toEqual([open("a1", "Find auth bugs")]);
});

test("a subagent without a description is named by its type", async ($, on) => {
	const world = stubWorld(on, { agents: AGENTS });
	await $.turn.start({ turnId: "t1", text: "", agentId: "a2" });
	await world.clock.settle();
	expect(world.panes()).toEqual([open("a2", "general-purpose", "general-purpose")]);
});

test("a slow pane open delays neither the turn nor another subagent, and its end waits for it", async ($, on) => {
	let finishOpen = () => {};
	const opened = new Promise<void>(resolve => {
		finishOpen = resolve;
	});
	const world = stubWorld(on, {
		agents: AGENTS,
		run: async args => {
			if (args[1] === "open" && args.includes("a1")) await opened;
			return {};
		},
	});
	await $.turn.start({ turnId: "t1", text: "", agentId: "a1" });
	await $.turn.complete(endTurn("t1", "a1"));
	await $.turn.start({ turnId: "t2", text: "", agentId: "a2" });
	await world.clock.settle();
	expect(world.panes()).toEqual([open("a1", "Find auth bugs"), open("a2", "general-purpose", "general-purpose")]);
	finishOpen();
	await world.clock.settle();
	expect(world.panes().slice(2)).toEqual([done("a1")]);
});

test("the end of the session ends the open panes only", async ($, on) => {
	const world = stubWorld(on, { agents: AGENTS });
	await $.turn.start({ turnId: "t1", text: "", agentId: "a1" });
	await $.turn.start({ turnId: "t2", text: "", agentId: "a2" });
	await $.turn.complete(endTurn("t1", "a1"));
	await world.clock.settle();
	await $.session.end({ reason: "prompt_input_exit", sessionId: "s", resume: { id: "s" } });
	expect(world.panes().slice(2)).toEqual([done("a1"), done("a2")]);
});

test("the main turn opens no pane", async ($, on) => {
	const world = stubWorld(on);
	await $.turn.start({ turnId: "t1", text: "" });
	await $.turn.complete(endTurn("t1"));
	await world.clock.advance(10);
	expect(world.panes()).toEqual([]);
});

test("outside rexomp nothing runs", async ($, on) => {
	const world = stubWorld(on, { env: { REXOMP_BIN: ENV.REXOMP_BIN } });
	await $.turn.start({ turnId: "t1", text: "", agentId: "a1" });
	await $.turn.complete(endTurn("t1", "a1"));
	await $.tool.call({ tool: "Bash", command: "npm run dev", run_in_background: true });
	await world.clock.advance(10);
	expect(world.runs).toEqual([]);
	expect(world.calls[0]?.command).toBe("npm run dev");
});
