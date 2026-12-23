// The bridge to the Agenthail you run now, until its agents are plugins of their own.
import { local, plugin, type Session, SessionSources, sleep, str } from "@agenthail/api";
import { readToday } from "./sessions.ts";

const EVERY_MS = 5_000;
const Bridge = local("agenthail.today", { version: 1, params: {}, members: { problem: str() } });

export default plugin((host) => {
	host.serve(Bridge, (_params, self) => {
		const sessions = self.writable<readonly Session[]>([]);
		const problem = self.writable("");
		self.contribute(SessionSources, sessions);
		self.onLive(async (ctx) => {
			for (;;) {
				try {
					sessions.set(await readToday(ctx.abortSignal));
					problem.set("");
				} catch (error) {
					// The last list stays: a daemon restarting is no reason to lose it.
					problem.set(error instanceof Error ? error.message : String(error));
				}
				await sleep(EVERY_MS, ctx);
			}
		});
		return { problem: self.derive([problem], ([message]) => message) };
	});
});
