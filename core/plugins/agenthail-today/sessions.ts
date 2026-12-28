// Today's `agenthail list --json`, read as sessions.
import type { Session } from "@agenthail/api";
import type { Wait } from "./requests.ts";

type Row = {
	readonly id: string;
	readonly surface: string;
	readonly name?: string;
	readonly alias?: string;
	readonly status: string;
	readonly lastActive: string;
	readonly project?: { readonly displayName: string };
	readonly attention?: { readonly kind?: string; readonly reason: string };
	readonly waitingOn?: { readonly kind: string; readonly id: string; readonly since: string; readonly answerable?: boolean; readonly open?: readonly string[] };
	readonly ask?: { readonly title: string };
};

const STATES: Readonly<Record<string, Session["state"]>> = { busy: "working", idle: "idle" };

export function toSession(row: Row): Session {
	return {
		key: `${row.surface}:${row.id}`,
		agent: row.surface,
		title: row.alias ? `@${row.alias}` : row.name || row.id,
		place: row.project?.displayName ?? null,
		state: STATES[row.status] ?? "offline",
		request: row.ask?.title || row.attention?.reason || null,
		lastActive: row.lastActive,
	};
}

/** Reads the running Agenthail. It only lists: nothing here can change a session. */
export async function readToday(signal: AbortSignal | undefined): Promise<{ sessions: Session[]; waits: Wait[] }> {
	const command = process.env.AGENTHAIL_BIN ?? "agenthail";
	const child = Bun.spawn([command, "list", "--json"], { stdout: "pipe", stderr: "pipe", ...(signal && { signal }) });
	const [text, problem, code] = await Promise.all([
		new Response(child.stdout).text(),
		new Response(child.stderr).text(),
		child.exited,
	]);
	if (code !== 0) throw new Error(`agenthail list exited ${code}: ${problem.trim()}`);
	const rows = (JSON.parse(text) as { sessions: Row[] }).sessions;
	const waits = rows.flatMap(({ id, waitingOn: on, attention }): Wait[] => {
		if (on) return [{ chat: id, kind: on.kind, since: on.since, open: on.open ?? [on.id], answerable: on.answerable === true }];
		if (attention?.kind !== "ask" && attention?.kind !== "request") return [];
		return [{ chat: id, kind: attention.kind, since: "", open: [], answerable: true }];
	});
	return { sessions: rows.map(toSession), waits };
}
