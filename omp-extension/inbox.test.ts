import { describe, expect, test } from "bun:test";
import { existsSync, mkdirSync, mkdtempSync, readdirSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { DELIVER, Inbox, owners, type PingSink } from "./inbox.ts";

function setup(...ids: string[]) {
	const root = mkdtempSync(join(tmpdir(), "rexomp-inbox-"));
	mkdirSync(join(root, "new"), { recursive: true });
	for (const id of ids) post(root, id);
	return { root, inbox: new Inbox(root, "block:m", "/m") };
}

function post(root: string, id: string) {
	writeFileSync(join(root, "new", `${id}.json`), JSON.stringify({ id, kind: "wrap", from: "w", text: `${id} wrapped` }));
}

function recorder() {
	const sent: [string, boolean][] = [];
	const held: string[] = [];
	const sink: PingSink = { send: (text, start) => sent.push([text, start]), hold: text => held.push(text) };
	return { sent, held, sink };
}

const files = (root: string, ...dir: string[]) => {
	try {
		return readdirSync(join(root, ...dir)).filter(n => n.endsWith(".json")).sort();
	} catch {
		return [];
	}
};

describe("master inbox", () => {
	test("opening holds pending pings in the context and starts no turn", () => {
		const { root, inbox } = setup("01A", "01B");
		const { sent, held, sink } = recorder();
		expect(inbox.hold(sink)).toBe(2);
		expect(sent).toEqual([]);
		expect(held).toEqual(["REXOMP-PING 01A wrap: 01A wrapped", "REXOMP-PING 01B wrap: 01B wrapped"]);
		expect(files(root, "held", "block:m")).toEqual(["01A.json", "01B.json"]);
		expect(files(root, "new")).toEqual([]);
		expect(inbox.held()).toBe(2);
		// Nothing left for live delivery: each ping reaches the agent once.
		expect(inbox.deliver(sink, true)).toBe(0);
		// The user's next turn has them.
		expect(inbox.release()).toBe(2);
		expect(files(root, "done")).toEqual(["01A.json", "01B.json"]);
		expect(inbox.held()).toBe(0);
	});

	test("pings arriving after open are delivered live: the first starts a turn when idle", () => {
		const { root, inbox } = setup();
		const { sent, sink } = recorder();
		inbox.hold(sink);
		post(root, "01C");
		post(root, "01D");
		expect(inbox.deliver(sink, true)).toBe(2);
		expect(sent).toEqual([
			["REXOMP-PING 01C wrap: 01C wrapped", true],
			["REXOMP-PING 01D wrap: 01D wrapped", false],
		]);
		// omp may drop what it queued: only a ping the conversation shows is done.
		expect(files(root, "claimed", "block:m")).toEqual(["01C.json", "01D.json"]);
		inbox.shown("REXOMP-PING 01C wrap: 01C wrapped");
		expect(files(root, "done")).toEqual(["01C.json"]);
		expect(files(root, "claimed", "block:m")).toEqual(["01D.json"]);
	});

	test("a change of conversation puts back what the new one lacks, unless omp kept its queue", () => {
		const { root, inbox } = setup("01A", "01B");
		inbox.hold(recorder().sink);
		post(root, "01C");
		inbox.deliver(recorder().sink, false);
		inbox.follow(() => "REXOMP-PING 01A wrap", true);
		expect(files(root, "held", "block:m")).toEqual(["01A.json"]);
		expect(files(root, "claimed", "block:m")).toEqual(["01C.json"]);
		expect(files(root, "new")).toEqual(["01B.json"]);
		inbox.follow(() => "", false);
		expect(files(root, "new")).toEqual(["01A.json", "01B.json", "01C.json"]);
		// omp was still sending it: it is not sent twice.
		inbox.shown("REXOMP-PING 01C wrap: 01C wrapped");
		expect(files(root, "done")).toEqual(["01C.json"]);
	});

	test("a sent ping no turn shows is told once", () => {
		const { inbox } = setup("01A");
		inbox.deliver(recorder().sink, true, 1000);
		expect(inbox.unread(1000)).toEqual([]);
		expect(inbox.unread(1001)).toEqual(["01A"]);
		expect(inbox.unread(1001)).toEqual([]);
	});

	test("a failed send puts the ping back for the next try", () => {
		const { root, inbox } = setup("01E");
		const failing: PingSink = {
			send: () => {
				throw new Error("busy");
			},
			hold: () => {
				throw new Error("busy");
			},
		};
		expect(inbox.hold(failing)).toBe(0);
		expect(inbox.deliver(failing, true)).toBe(0);
		expect(files(root, "new")).toEqual(["01E.json"]);
	});

	test("the dashboard's request to hand held pings over is used once", () => {
		const { root, inbox } = setup("01F");
		inbox.hold(recorder().sink);
		expect(inbox.deliverRequested()).toBe(false);
		writeFileSync(join(root, "held", "block:m", DELIVER), "");
		expect(inbox.deliverRequested()).toBe(true);
		expect(inbox.deliverRequested()).toBe(false);
		expect(existsSync(join(root, "held", "block:m", DELIVER))).toBe(false);
	});

	test("recovery: claimed pings in the transcript are done, held ones stay held, the rest are new again", () => {
		const { root, inbox } = setup();
		mkdirSync(join(root, "claimed", "block:m"), { recursive: true });
		mkdirSync(join(root, "held", "block:m"), { recursive: true });
		for (const [dir, id] of [
			["claimed", "01G"],
			["claimed", "01H"],
			["held", "01I"],
			["held", "01J"],
		]) {
			writeFileSync(join(root, dir, "block:m", `${id}.json`), "{}");
		}
		const reads: boolean[] = [];
		inbox.recover(full => {
			reads.push(full);
			return full ? "… REXOMP-PING 01G wrap … REXOMP-PING 01I wrap …" : "… REXOMP-PING 01I wrap …";
		});
		// 01G is not in the tail: the whole transcript is read.
		expect(reads).toEqual([false, true]);
		expect(files(root, "done")).toEqual(["01G.json"]);
		expect(files(root, "held", "block:m")).toEqual(["01I.json"]);
		expect(files(root, "new")).toEqual(["01H.json", "01J.json"]);
		expect(files(root, "claimed", "block:m")).toEqual([]);
	});

	test("recovery reads only the tail when it has every id, and nothing when nothing is left", () => {
		const { root, inbox } = setup();
		const reads: boolean[] = [];
		const transcript = (full: boolean) => {
			reads.push(full);
			return "REXOMP-PING 01K wrap";
		};
		inbox.recover(transcript);
		expect(reads).toEqual([]);
		mkdirSync(join(root, "claimed", "block:m"), { recursive: true });
		writeFileSync(join(root, "claimed", "block:m", "01K.json"), "{}");
		inbox.recover(transcript);
		expect(reads).toEqual([false]);
		expect(files(root, "done")).toEqual(["01K.json"]);
	});
});

describe("rexompTab inbox", () => {
	function tab(slug: string, ...messages: object[]) {
		const state = mkdtempSync(join(tmpdir(), "rexomp-tab-inbox-"));
		const inbox = Inbox.open(state, "block:t", { tab: slug });
		const root = join(state, "inbox", "tabs", slug);
		mkdirSync(join(root, "new"), { recursive: true });
		for (const m of messages) writeFileSync(join(root, "new", `${(m as { id: string }).id}.json`), JSON.stringify(m));
		return { state, root, inbox };
	}

	test("claims only its own inbox and names the child or the parent who sent each ping", () => {
		const { state, root, inbox } = tab(
			"parent-x",
			{ id: "01R", kind: "report", from: "child-a", text: "PR opened https://x/pull/2" },
			{ id: "01W", kind: "wrap", from: "child-a", text: "child-a wrapped: success", ref: "summaries/parent-x/child-a.md" },
		);
		mkdirSync(join(state, "inbox", "new"), { recursive: true });
		writeFileSync(join(state, "inbox", "new", "01M.json"), JSON.stringify({ id: "01M", kind: "wrap", from: "w", text: "w" }));
		const { sent, sink } = recorder();
		expect(inbox.deliver(sink, false)).toBe(2);
		expect(sent).toEqual([
			["REXOMP-PING 01R report from your child tab child-a: PR opened https://x/pull/2", false],
			[
				`REXOMP-PING 01W wrap from your child tab child-a: child-a wrapped: success (${join(state, "memory", "summaries", "parent-x", "child-a.md")})`,
				false,
			],
		]);
		inbox.shown(sent[0][0]);
		expect(files(root, "done")).toEqual(["01R.json"]);
		// The masters' inbox is not this tab's.
		expect(files(state, "inbox", "new")).toEqual(["01M.json"]);
	});

	test("a tell is shown as coming from the parent; held at open, then recovered from the transcript", () => {
		const { root, inbox } = tab("child-a", { id: "01T", kind: "tell", from: "parent:parent-x", text: "rebase on main" });
		const { held, sink } = recorder();
		expect(inbox.hold(sink)).toBe(1);
		expect(held).toEqual(["REXOMP-PING 01T tell from your parent tab parent-x: rebase on main"]);
		expect(files(root, "held", "block:t")).toEqual(["01T.json"]);
		// The agent died before a turn: the resumed transcript lacks it, so it is new again.
		inbox.recover(() => "");
		expect(files(root, "new")).toEqual(["01T.json"]);
	});
});

describe("owners", () => {
	const of = (role: string, env: Record<string, string> = {}) => owners({ REXOMP_ROLE: role, REX_BLOCK: "b1", ...env });
	const told = { REXOMP_SUBAGENTS: "1" };

	test("without subagents, only masters and tabs have an inbox", () => {
		expect(of("master")).toEqual([{}]);
		expect(of("rexomp_tab", { REXOMP_SLUG: "w1" })).toEqual([{ tab: "w1" }]);
		expect(of("ask")).toEqual([]);
	});

	test("an agent told of subagents gets their answers where nobody else reads", () => {
		expect(of("master", told)).toEqual([{}, { agent: "b1" }]);
		expect(of("rexomp_tab", { ...told, REXOMP_SLUG: "w1" })).toEqual([{ tab: "w1" }]);
		for (const role of ["ask", "trigger", "setup", "dashboard"]) expect(of(role, told)).toEqual([{ agent: "b1" }]);
	});

	test("a subagent reads its own only", () => {
		expect(of("sub", { ...told, REXOMP_SUB: "s1", REXOMP_SLUG: "w1" })).toEqual([{ sub: "s1" }]);
	});
});

test("a block's inbox and a subagent's are apart, and each knows its announcements", () => {
	const state = mkdtempSync(join(tmpdir(), "rexomp-state-"));
	const agent = Inbox.open(state, "b1", { agent: "b1" });
	const sub = Inbox.open(state, "b2", { sub: "s1" });
	expect(agent.dir("new")).toBe(join(state, "inbox", "agents", "b1", "new"));
	expect(sub.dir("held")).toBe(join(state, "inbox", "subs", "s1", "held", "b2"));
	expect([{}, { agent: "b1" }, { sub: "s1" }].map(owner => agent.is(owner))).toEqual([false, true, false]);
	expect(Inbox.open(state, "b1").is({})).toBe(true);
});
