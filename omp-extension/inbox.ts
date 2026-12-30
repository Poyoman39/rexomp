// An inbox (§6.4, §7.7): the masters', one rexompTab's, one subagent's or one block's. Files move by rename between `new/`,
// `claimed/<block>/`, `held/<block>/` and `done/`, so each ping reaches exactly one agent exactly once.
import { existsSync, mkdirSync, readdirSync, readFileSync, renameSync, rmSync } from "node:fs";
import { join } from "node:path";
import { type InboxMessage, pingText } from "./lib.ts";

/** How a ping reaches the agent. */
export interface PingSink {
	/** As a user-turn message: starts a turn when `start`, else queued behind the running one. */
	send(text: string, start: boolean): void;
	/** Into the context, without starting a turn: the next turn sees it. */
	hold(text: string): void;
}

/** The file `rexomp dashboard deliver-inbox` drops to hand held pings over now. */
export const DELIVER = ".deliver";

type Box = "new" | "claimed" | "held" | "done";

/** Whose inbox, as `inbox.available` names it; none for the masters'. */
export type Owner = { tab?: string; agent?: string; sub?: string };

/** The inboxes an agent delivers. The masters' is shared, so a master told of subagents gets their answers
 * in its block's own, like the agents that have no other. A subagent never reads its caller's. */
export function owners(env: Record<string, string | undefined>): Owner[] {
	const own = env.REXOMP_SUBAGENTS ? [{ agent: env.REX_BLOCK }] : [];
	if (env.REXOMP_ROLE === "sub") return env.REXOMP_SUB ? [{ sub: env.REXOMP_SUB }] : [];
	if (env.REXOMP_ROLE === "master") return [{}, ...own];
	if (env.REXOMP_ROLE === "rexomp_tab" && env.REXOMP_SLUG) return [{ tab: env.REXOMP_SLUG }];
	return own;
}

export class Inbox {
	/** When each ping was sent, by id. */
	private readonly sent = new Map<string, number>();

	constructor(
		private readonly root: string,
		private readonly block: string,
		private readonly memory: string,
		private readonly owner: Owner = {},
	) {}

	/** The inbox of `owner` in `$REXOMP_STATE` `state`. */
	static open(state: string, block: string, owner: Owner = {}): Inbox {
		const { tab, agent, sub } = owner;
		const path = tab ? ["tabs", tab] : agent ? ["agents", agent] : sub ? ["subs", sub] : [];
		return new Inbox(join(state, "inbox", ...path), block, join(state, "memory"), owner);
	}

	/** Whether an `inbox.available` naming `owner` is about this inbox. */
	is(owner: Owner): boolean {
		return owner.tab === this.owner.tab && owner.agent === this.owner.agent && owner.sub === this.owner.sub;
	}

	dir(name: Box): string {
		return name === "claimed" || name === "held" ? join(this.root, name, this.block) : join(this.root, name);
	}

	private names(name: Box): string[] {
		try {
			return readdirSync(this.dir(name))
				.filter(n => n.endsWith(".json"))
				.sort();
		} catch {
			return [];
		}
	}

	private move(from: Box, to: Box, name: string): boolean {
		try {
			mkdirSync(this.dir(to), { recursive: true });
			renameSync(join(this.dir(from), name), join(this.dir(to), name));
			return true;
		} catch {
			return false;
		}
	}

	/** Claims each new message by rename and hands its text to `put`; a failure puts it back. */
	private take(put: (text: string) => void, taken: (name: string) => void): number {
		let count = 0;
		for (const name of this.names("new")) {
			if (!this.move("new", "claimed", name)) continue;
			let message: InboxMessage;
			try {
				message = JSON.parse(readFileSync(join(this.dir("claimed"), name), "utf8"));
				put(pingText(message, this.memory, this.owner.tab !== undefined));
			} catch {
				this.move("claimed", "new", name);
				continue;
			}
			taken(name);
			count++;
		}
		return count;
	}

	/** Live delivery: when idle, the first ping starts a turn and the rest queue behind it. Each stays
	 * claimed until the conversation shows it: omp can drop what it queued. */
	deliver(sink: PingSink, idle: boolean, now = Date.now()): number {
		let start = idle;
		return this.take(
			text => {
				sink.send(text, start);
				start = false;
			},
			name => this.sent.set(name, now),
		);
	}

	/** A user message entered the conversation: the pings in it are delivered. */
	shown(text: string) {
		for (const [, id] of text.matchAll(/REXOMP-PING (\S+)/g)) {
			const name = `${id}.json`;
			const sent = this.sent.delete(name);
			// Put back by `follow` while omp was still sending it.
			if (!this.move("claimed", "done", name) && sent) this.move("new", "done", name);
		}
	}

	/** Ids of the pings sent before `time` and never shown, each returned once. */
	unread(time: number): string[] {
		return this.names("claimed")
			.filter(name => (this.sent.get(name) ?? Number.POSITIVE_INFINITY) < time && this.sent.delete(name))
			.map(name => name.slice(0, -".json".length));
	}

	/** At open: pending pings go into the context without a turn and wait in `held/` until one starts. */
	hold(sink: PingSink): number {
		return this.take(
			text => sink.hold(text),
			name => this.move("claimed", "held", name),
		);
	}

	/** A turn started: the held pings are in it. */
	release(): number {
		let count = 0;
		for (const name of this.names("held")) if (this.move("held", "done", name)) count++;
		return count;
	}

	held(): number {
		return this.names("held").length;
	}

	/** Whether the user asked to hand the held pings over now; the request is used up. */
	deliverRequested(): boolean {
		const file = join(this.dir("held"), DELIVER);
		if (!existsSync(file)) return false;
		rmSync(file, { force: true });
		return true;
	}

	/**
	 * What a previous agent in this block left (it died): a claimed ping is done when the
	 * transcript has it, else new again; a held one stays held when the resumed context has it.
	 * `transcript(false)` is its tail, read first; the whole of it is read only when an id is missing.
	 */
	recover(transcript: (full: boolean) => string) {
		this.settle(this.names("claimed"), this.names("held"), transcript);
	}

	/** The conversation changed to one whose context is `context()`: the pings it lacks are new again,
	 * except the sent ones when omp's queue moved along (`queued`). */
	follow(context: () => string, queued: boolean) {
		this.settle(queued ? [] : this.names("claimed"), this.names("held"), context);
	}

	private settle(claimed: string[], held: string[], transcript: (full: boolean) => string) {
		if (!claimed.length && !held.length) return;
		const ping = (name: string) => `REXOMP-PING ${name.slice(0, -".json".length)}`;
		let text = transcript(false);
		if (![...claimed, ...held].every(name => text.includes(ping(name)))) text = transcript(true);
		const has = (name: string) => text.includes(ping(name));
		for (const name of claimed) this.move("claimed", has(name) ? "done" : "new", name);
		for (const name of held) if (!has(name)) this.move("held", "new", name);
	}
}
