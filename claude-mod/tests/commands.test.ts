import { expect, test } from "claude-code/testing";
import { SESSION, stubWorld } from "./harness.ts";

const BUILT_IN = ["rx-ask", "rx-config", "rx-dashboard", "rx-reinit", "rx-respawn", "rx-spawn", "rx-wrap"];
const command = (name: string) => ({ plugin: "deploy", name, description: "Deploy status", template: "Run the status." });
const typed = (name: string, args: string) =>
	({ command: name, args, origin: { kind: "composer" }, presentation: { isFullscreen: false, columns: 80 } }) as const;
const list = (stdout: string) => (args: readonly string[]) => (args[0] === "plugin" ? { stdout } : undefined);

test("plugin commands join the built-in ones and send their template with the arguments", async ($, on) => {
	const names = ["rx-deploy-status", "deploy-status", "rx-Deploy", "rx-a.b", `rx-${"a".repeat(62)}`];
	const world = stubWorld(on, { run: list(JSON.stringify(names.map(command))) });
	await $.session.start(SESSION);
	expect([...world.commands].sort()).toEqual(BUILT_IN);
	await world.clock.advance(5);
	expect(world.commands.slice(BUILT_IN.length)).toEqual(["rx-deploy-status"]);

	await $.command.run(typed("rx-deploy-status", ""));
	await $.command.run(typed("rx-deploy-status", " prod "));
	await $.command.run(typed("rx-ask", "why"));
	await world.clock.advance(5);
	expect(world.prompts).toEqual(["Run the status.", "Run the status.\n\nprod", "Built-in why"]);
});

test("a command of nobody's passes through", async ($, on) => {
	const world = stubWorld(on, { run: list(JSON.stringify([command("rx-deploy-status")])) });
	await $.session.start(SESSION);
	await world.clock.advance(5);
	expect((await $.command.run(typed("rx-other", ""))).text).toBe("not ours");
});

for (const [name, answer] of [
	["fails", { exitCode: 1, stdout: "[]" }],
	["cannot start", { deny: "no binary" }],
	["prints no JSON", { stdout: "oops" }],
	["never answers", new Promise<never>(() => {})],
] as const) {
	test(`the built-in commands work when the plugin list ${name}`, async ($, on) => {
		const world = stubWorld(on, { run: args => (args[0] === "plugin" ? answer : undefined) });
		await $.session.start(SESSION);
		await world.clock.advance(5);
		await $.command.run(typed("rx-ask", "why"));
		await world.clock.advance(5);
		expect([...world.commands].sort()).toEqual(BUILT_IN);
		expect(world.prompts).toEqual(["Built-in why"]);
	});
}
