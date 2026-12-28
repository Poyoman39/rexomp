import { expect, test } from "claude-code/testing";
import { endTurn, ENV, SESSION, stubWorld } from "./harness.ts";

const warning = (role: string, ...files: string[]) =>
	[
		`rexomp: this ${role} session changed files of the main checkout, which it must not do:`,
		...files.map(file => `- ${file}`),
		"Undo only your own changes to these files now. For a file already modified before this session, undo only your edit and keep the rest. Never touch other files, and never use git checkout, reset, stash or clean here.",
	].join("\n");

for (const role of ["ask", "trigger", "setup", "dashboard"]) {
	test(`${role} is warned once per distinct state of the checkout`, async ($, on) => {
		const world = stubWorld(on, { role });
		world.files.set("old.ts", { status: " M", mtimeMs: 1 });
		await $.session.start(SESSION);
		await $.turn.complete(endTurn("t1"));
		await world.clock.advance(5);
		expect(world.prompts).toEqual([]);

		world.files.set("old.ts", { status: " M", mtimeMs: 2 });
		world.files.set("new.ts", { status: "??", mtimeMs: 1 });
		await $.turn.complete(endTurn("t2"));
		expect(world.prompts).toEqual([]);
		await world.clock.advance(5);
		const first = warning(role, "new.ts", "old.ts (already modified before this session started)");
		expect(world.prompts).toEqual([first]);

		await $.turn.complete(endTurn("t3"));
		await world.clock.advance(5);
		expect(world.prompts).toEqual([first]);

		world.files.delete("new.ts");
		await $.turn.complete(endTurn("t4"));
		await world.clock.advance(5);
		expect(world.prompts.slice(1)).toEqual([warning(role, "old.ts (already modified before this session started)")]);
	});
}

test("a warning Claude Code dropped is sent again after the next turn", async ($, on) => {
	let stopped = true;
	const world = stubWorld(on, { role: "ask", accepts: () => !stopped });
	await $.session.start(SESSION);
	world.files.set("new.ts", { status: "??", mtimeMs: 1 });
	await $.turn.complete(endTurn("t1"));
	await world.clock.advance(5);
	stopped = false;
	await $.turn.complete(endTurn("t2"));
	await world.clock.advance(5);
	expect(world.prompts).toEqual([warning("ask", "new.ts")]);
});

test("the end of a subagent's turn checks nothing", async ($, on) => {
	const world = stubWorld(on, { role: "ask" });
	await $.session.start(SESSION);
	world.files.set("new.ts", { status: "??", mtimeMs: 1 });
	await $.turn.complete(endTurn("t1", "a1"));
	await world.clock.advance(5);
	expect(world.prompts).toEqual([]);
});

const { REXOMP_ROOT_PATH: _, ...ROOTLESS } = ENV;
for (const [name, env] of [
	["the master", { ...ENV, REXOMP_ROLE: "master" }],
	["a rexompTab", { ...ENV, REXOMP_ROLE: "rexomp_tab" }],
	["an ask agent without a main checkout", { ...ROOTLESS, REXOMP_ROLE: "ask" }],
] as const) {
	test(`${name} gets no diff warning`, async ($, on) => {
		const world = stubWorld(on, { env });
		await $.session.start(SESSION);
		world.files.set("new.ts", { status: "??", mtimeMs: 1 });
		await $.turn.complete(endTurn("t1"));
		await world.clock.advance(5);
		expect(world.prompts).toEqual([]);
	});
}
