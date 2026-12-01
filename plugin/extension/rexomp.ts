import type { ExtensionAPI, ExtensionContext } from "@oh-my-pi/pi-coding-agent";

const panes = new Map<string, Promise<string | undefined>>();

export default function rexomp(pi: ExtensionAPI) {
	const parentBlock = process.env.REX_BLOCK;

	const isWatched = (ctx: ExtensionContext) =>
		Boolean(parentBlock) && ctx.agent.kind === "sub" && ctx.agent.name !== "advisor";

	const openPane = (ctx: ExtensionContext) =>
		pi.exec("rex", [
			"split",
			"-b",
			parentBlock ?? "",
			"--split",
			"below",
			"--focus=false",
			"--json",
			"--label",
			`${ctx.agent.id} · ● working`,
			"--",
			"{{rexomp}}",
			"view",
			ctx.sessionManager.getSessionFile() ?? "",
		])
			.then((result): string | undefined => JSON.parse(result.stdout).block_ids?.[0])
			.catch(() => undefined);

	const runOnPane = (sessionId: string, buildArgs: (block: string) => string[]) =>
		panes
			.get(sessionId)
			?.then((block) => (block ? pi.exec("rex", buildArgs(block)) : undefined))
			.catch(() => undefined);

	pi.on("agent_start", (_event, ctx) => {
		if (!isWatched(ctx)) return;
		const sessionId = ctx.sessionManager.getSessionId();
		if (panes.has(sessionId)) {
			runOnPane(sessionId, (block) => ["block", "rename", block, `${ctx.agent.id} · ● working`]);
			return;
		}
		panes.set(sessionId, openPane(ctx));
	});

	pi.on("agent_end", (_event, ctx) => {
		if (!isWatched(ctx)) return;
		runOnPane(ctx.sessionManager.getSessionId(), (block) => ["block", "rename", block, `${ctx.agent.id} · ○ idle`]);
	});

	pi.on("session_shutdown", (_event, ctx) => {
		if (!isWatched(ctx)) return;
		const sessionId = ctx.sessionManager.getSessionId();
		runOnPane(sessionId, (block) => ["block", "close", block]);
		panes.delete(sessionId);
	});
}
