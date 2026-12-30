// The bridge to the Agenthail you run now, until its agents are plugins of their own.
import { local, defineFacet, type Session, RequestHandlers, Requests, SessionSources, sleep, str } from "@agenthail/api";
import { AGENT, handler, type Place, readPlace, readPlaces, type Wait } from "./requests.ts";
import { readToday } from "./sessions.ts";

const EVERY_MS = Number(process.env.AGENTHAIL_READ_EVERY_MS ?? 5_000);
const READ_MS = 60_000;
const Bridge = local("agenthail.today", { version: 1, params: {}, members: { problem: str() } });

const Questions = local("agenthail.today.questions", { version: 1, params: {}, members: {} });

/** What today's list says chats wait on. */
let waits: readonly Wait[] = [];
/** Why today's list couldn't be read: a prompt only a terminal can answer may then be missing. */
let unlisted: string | null = "The list of chats hasn't been read yet.";

export default defineFacet((host) => {
	host.serve(Bridge, (_params, self) => {
		const sessions = self.writable<readonly Session[]>([]);
		const problem = self.writable("");
		self.contribute(SessionSources, sessions);
		self.onLive(async (ctx) => {
			for (;;) {
				try {
					const now = await readToday(ctx.abortSignal);
					sessions.set(now.sessions);
					waits = now.waits;
					unlisted = null;
					problem.set("");
				} catch (error) {
					// The last list stays: a daemon restarting is no reason to lose it.
					unlisted = "The list of chats couldn't be read.";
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
			const signal = () => AbortSignal.any([AbortSignal.timeout(READ_MS), ...(ctx.abortSignal ? [ctx.abortSignal] : [])]);
			const words = (error: unknown) => (error instanceof Error ? error.message : String(error));
			let places: Place[] = [{ place: "", name: "", problem: null }];
			const problems = new Map<string, string>();
			const reading = new Set<string>();
			const say = () =>
				requests.setSources({ agent: AGENT, sources: places.map((one) => ({ agent: AGENT, ...one, problem: one.problem ?? problems.get(one.place) ?? (one.place === "" ? unlisted : null) })) }, ctx);
			const mine = (place: string) => requests.open.value.filter((card) => card.agent === AGENT && card.request.place === place).map((card) => card.request);

			/** Each computer goes at its own pace, so a slow one holds up no other. */
			const read = async (place: string) => {
				if (reading.has(place)) return;
				reading.add(place);
				try {
					const from = requests.seq.value;
					const problem = await readPlace(place, mine(place), waits, signal(), (news) => requests.report({ agent: AGENT, from, ...news }, ctx));
					problem ? problems.set(place, problem) : problems.delete(place);
				} catch (error) {
					problems.set(place, words(error));
				} finally {
					reading.delete(place);
				}
				if (!ctx.abortSignal?.aborted) await say();
			};
			for (;;) {
				try {
					const from = requests.seq.value;
					places = await readPlaces(signal());
					const paired = new Set(places.map(({ place }) => place));
					for (const { place, chat } of requests.open.value.filter(({ agent }) => agent === AGENT).map(({ request }) => request))
						if (!paired.has(place))
							for (const covers of ["stops", "chat"] as const) await requests.report({ agent: AGENT, from, place, covers, chat, requests: [] }, ctx);
				} catch (error) {
					problems.set("", words(error));
				}
				await say();
				for (const { place, problem } of places) if (problem === null) void read(place).catch(() => {});
				await sleep(EVERY_MS, ctx);
			}
		});
		return {};
	});
});
