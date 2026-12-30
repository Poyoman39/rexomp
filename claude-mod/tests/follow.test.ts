import { expect, test } from "claude-code/testing";
import { ENV, SESSION, stubWorld, TRANSCRIPT, typed } from "./harness.ts";

const NEXT = "/sessions/next.jsonl";
const PING = { id: "p1", text: "REXOMP-PING p1 item" };
const MASTER = { ...ENV, REXOMP_ROLE: "master" };

/** A masters' inbox that one block claims, puts back and holds. */
function inbox() {
	let box = "new";
	return {
		list: (path: string) => (box === "held" && path.includes("/held/") ? ["p1.json"] : []),
		run: ([command, step]: readonly string[]) => {
			if (command !== "_inbox") return undefined;
			const isNew = box === "new";
			if (step === "claim" && isNew) box = "claimed";
			if (step === "hold") box = "held";
			if (step === "recover") box = "new";
			if (step === "done" || step === "release") box = "done";
			return { stdout: step === "claim" ? JSON.stringify(isNew ? [PING] : []) : "" };
		},
	};
}

const registered = (runs: readonly string[][]) =>
	runs.filter(([, method]) => method === "master.register").map(([, , params]) => JSON.parse(params ?? "").session_file);

test("a new conversation is recorded once and gets the ping the old one refused", async ($, on) => {
	let accepts = false;
	const world = stubWorld(on, { ...inbox(), env: { ...MASTER, REXOMP_INBOX_ON_OPEN: "deliver" }, accepts: () => accepts });
	await $.session.start(SESSION);
	await world.clock.advance(5);
	expect(world.prompts).toEqual([]);

	accepts = true;
	world.session.transcript = NEXT;
	await $.command.run(typed("clear"));
	await world.clock.advance(5);
	await $.command.run(typed("cost"));
	await world.clock.advance(5);
	expect(registered(world.runs)).toEqual([TRANSCRIPT, NEXT]);
	expect(world.runs).toContainEqual(["_inbox", "recover", "--transcript", NEXT]);
	expect(world.prompts).toEqual([PING.text]);
});

test("a ping held in the old conversation is held again in the new one, and starts no turn", async ($, on) => {
	const world = stubWorld(on, { ...inbox(), env: MASTER });
	await $.session.start(SESSION);
	await world.clock.advance(5);
	world.session.transcript = NEXT;
	await $.command.run(typed("clear"));
	await world.clock.advance(5);
	expect(world.notes.filter(note => note.includes(PING.text))).toHaveLength(2);
	expect(world.prompts).toEqual([]);
});

test("a session sent to the background neither takes the block's pings nor its record, and stays guarded", async ($, on) => {
	const world = stubWorld(on, {
		env: { ...MASTER, CLAUDE_CODE_SESSION_KIND: "bg" },
		run: ([command]) => (command === "_guard" ? { exitCode: 2, stdout: "refused" } : undefined),
	});
	await $.session.start(SESSION);
	await $.turn.start({ text: "x", turnId: "t1" });
	await world.clock.advance(5);
	expect(world.runs).toEqual([]);
	expect((await $.tool.call({ tool: "Write", file_path: "/repo/a", content: "" })).deny).toBe("refused");
});
