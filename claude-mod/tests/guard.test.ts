import { expect, test } from "claude-code/testing";
import { stubWorld } from "./harness.ts";

const FAILED = "rexomp: the write guard could not run; refused.";
const CALLS = [
	{ tool: "Write", file_path: "/repo/a.ts", content: "x" },
	{ tool: "Bash", command: "ls" },
] as const;

for (const [name, answer, deny] of [
	["exits with 0", { exitCode: 0 }, undefined],
	["exits with 2 and a reason", { exitCode: 2, stdout: "refused by the guard\n" }, "refused by the guard"],
	["exits with 2 and no reason, as a usage error does", { exitCode: 2 }, FAILED],
	["exits with 1", { exitCode: 1, stdout: "partial" }, FAILED],
	["panics (101)", { exitCode: 101 }, FAILED],
	["cannot start or times out", { deny: "timed out" }, FAILED],
] as const) {
	test(`a guard that ${name} ${deny ? "refuses" : "allows"} the call`, async ($, on) => {
		const world = stubWorld(on, { run: args => (args[0] === "_guard" ? answer : undefined) });
		for (const call of CALLS) expect((await $.tool.call(call)).deny).toBe(deny);
		expect(world.calls).toHaveLength(deny ? 0 : CALLS.length);
	});
}
