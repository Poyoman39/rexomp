import { expect, test } from "claude-code/testing";
import { stubWorld } from "./harness.ts";

const WRAPPED = `'/bin/rexomp' term --label 'Start it'\\''s server' -- 'echo '\\''hi'\\'' && npm run dev'`;
const COMMAND = "echo 'hi' && npm run dev";
const CALL = { tool: "Bash", command: COMMAND, description: "Start it's server", run_in_background: true } as const;

test("a background command runs in a service pane, after the guard judged the original", async ($, on) => {
	const world = stubWorld(on);
	await $.tool.call({ ...CALL, timeout: 5000 });
	expect(world.runs[0]).toEqual(["_guard", "--tool", "Bash", "--command", COMMAND, "--agent", "claude"]);
	expect(world.calls[0]).toMatchObject({
		tool: "Bash",
		command: WRAPPED,
		description: "Start it's server",
		run_in_background: true,
		timeout: 5000,
	});
});

test("without a description the label is the command's first words", async ($, on) => {
	const world = stubWorld(on);
	await $.tool.call({ tool: "Bash", command: "npm run dev -- --port 3000", run_in_background: true });
	expect(world.calls[0]?.command).toBe("'/bin/rexomp' term --label 'npm run dev --' -- 'npm run dev -- --port 3000'");
});

test("foreground commands and commands already in a pane are left alone", async ($, on) => {
	const world = stubWorld(on);
	const commands = ["rexomp term --label x -- 'npm run dev'", "/bin/rexomp term --label x -- y", WRAPPED];
	await $.tool.call({ tool: "Bash", command: "npm test", description: "Test" });
	await $.tool.call({ tool: "Bash", command: "npm test", run_in_background: false });
	for (const command of commands) await $.tool.call({ tool: "Bash", command, run_in_background: true });
	expect(world.calls.map(call => call.command)).toEqual(["npm test", "npm test", ...commands]);
});

test("gh pr create in the background still refreshes the PR", async ($, on) => {
	const world = stubWorld(on);
	await $.tool.call({ ...CALL, command: "gh pr create --fill" });
	await world.clock.settle();
	expect(world.runs).toContainEqual(["_pr-refresh"]);
});

test("a refused command never runs", async ($, on) => {
	const world = stubWorld(on, { run: args => (args[0] === "_guard" ? { exitCode: 2, stdout: "refused by the guard\n" } : undefined) });
	expect((await $.tool.call(CALL)).deny).toBe("refused by the guard");
	expect(world.calls).toEqual([]);
});

test("a guard that cannot run refuses", async ($, on) => {
	const world = stubWorld(on, { run: args => (args[0] === "_guard" ? { deny: "no binary" } : undefined) });
	expect((await $.tool.call(CALL)).deny).toBe("rexomp: the write guard could not run; refused.");
	expect(world.calls).toEqual([]);
});

test("a failure outside the guard refuses nothing", async ($, on) => {
	const world = stubWorld(on, { run: args => (args[0] === "_guard" ? undefined : { deny: "no binary" }) });
	const answer = await $.tool.call({ ...CALL, command: "gh pr create" });
	expect(answer.deny).toBeUndefined();
	expect(world.calls).toHaveLength(1);
});

type Verdict = { decision: "allow" | "ask" | "deny"; rule?: string; hook?: string };

/** Claude Code's verdict on the original command, then on its rewrite, then what the call gets. */
const VERDICTS: readonly [name: string, original: Verdict | "throws", rewrite: Verdict, expected: Verdict["decision"]][] = [
	["an allow rule on the original runs the service", { decision: "allow", rule: "Bash(npm:*)" }, { decision: "ask" }, "allow"],
	["a deny rule on the original refuses", { decision: "deny", rule: "Bash(npm:*)" }, { decision: "allow" }, "deny"],
	["a deny on the original beats an ask rule", { decision: "deny" }, { decision: "ask", rule: "Bash(* term *)" }, "deny"],
	["a deny on the rewrite refuses", { decision: "allow" }, { decision: "deny", rule: "Bash(* term *)" }, "deny"],
	["an ask rule on the original asks", { decision: "ask", rule: "Bash(npm:*)" }, { decision: "allow" }, "ask"],
	["an ask rule on the rewrite asks", { decision: "allow" }, { decision: "ask", rule: "Bash(* term *)" }, "ask"],
	["a settings hook that asks about the rewrite asks", { decision: "allow" }, { decision: "ask", hook: "PreToolUse" }, "ask"],
	["an original nothing allows asks", { decision: "ask" }, { decision: "allow", rule: "Bash(* term *)" }, "ask"],
	["two plain asks ask", { decision: "ask" }, { decision: "ask" }, "ask"],
	["a failed check on the original leaves the rewrite allowed", "throws", { decision: "allow" }, "allow"],
	["a failed check on the original leaves the rewrite asked about", "throws", { decision: "ask" }, "ask"],
];

for (const [name, original, rewrite, expected] of VERDICTS) {
	test(name, async ($, on) => {
		let asked = false;
		on("tool.check", { input: { command: WRAPPED } }, () => rewrite);
		if (original !== "throws") on("tool.check", { input: { command: COMMAND } }, () => original);
		on("classic.PermissionRequest", () => {
			asked = true;
			return {};
		});
		const world = stubWorld(on);
		await $.tool.call(CALL);
		expect(world.calls.length > 0 ? "allow" : asked ? "ask" : "deny").toBe(expected);
	});
}

test("a command the model wrote as rexomp term is judged as written", async ($, on) => {
	const judged: unknown[] = [];
	on("tool.check", ($, e) => {
		judged.push(e.input);
		return { decision: "allow" };
	});
	stubWorld(on);
	await $.tool.call({ tool: "Bash", command: WRAPPED, run_in_background: true });
	expect(judged).toEqual([{ command: WRAPPED, run_in_background: true }]);
});
