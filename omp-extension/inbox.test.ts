import { describe, expect, test } from "bun:test";
import { existsSync, mkdirSync, mkdtempSync, readdirSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { DELIVER, MasterInbox, type PingSink } from "./inbox.ts";

function setup(...ids: string[]) {
	const root = mkdtempSync(join(tmpdir(), "rexomp-inbox-"));
	mkdirSync(join(root, "new"), { recursive: true });
	for (const id of ids) post(root, id);
	return { root, inbox: new MasterInbox(root, "block:m", "/m") };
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
		expect(files(root, "done")).toEqual(["01C.json", "01D.json"]);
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
