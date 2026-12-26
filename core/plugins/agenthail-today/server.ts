// The bridge to the Agenthail you run now, until its agents are plugins of their own.
import { local, defineFacet, type Session, RequestHandlers, Requests, SessionSources, sleep, str } from "@agenthail/api";
import { AGENT, handler, readRequests } from "./requests.ts";
import { readToday } from "./sessions.ts";

const EVERY_MS = 5_000;
const READ_MS = 60_000;
const Bridge = local("agenthail.today", { version: 1, params: {}, members: { problem: str() } });

const Questions = local("agenthail.today.questions", { version: 1, params: {}, members: {} });

export default defineFacet((host) => {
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
	host.serve(Questions, (_params, self) => {
		const requests = self.get(Requests, {});
		self.contribute(RequestHandlers, handler);
		self.onLive(async (ctx) => {
			for (;;) {
				try {
					const from = requests.seq.value;
					const known = new Map<string, Set<string>>();
					for (const { agent, request } of requests.open.value)
						if (agent === AGENT) known.set(request.chat, (known.get(request.chat) ?? new Set()).add(request.id));
					const { readings, problem } = await readRequests(known, AbortSignal.timeout(READ_MS));
					for (const reading of readings) await requests.report({ agent: AGENT, from, ...reading }, ctx);
					await requests.source({ agent: AGENT, problem }, ctx);
				} catch (error) {
					await requests.source({ agent: AGENT, problem: error instanceof Error ? error.message : String(error) }, ctx);
				}
				await sleep(EVERY_MS, ctx);
			}
		});
		return {};
	});
});
