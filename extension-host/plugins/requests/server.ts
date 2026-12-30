// Every agent's requests in one stored book, and the one way to answer them.
import { setTimeout as delay } from "node:timers/promises";
import {
	Answer, answerProblem, arr, Card, compile, type Ctx, defineFacet, int, obj, type Outcome, plugin, type Told, type Report, RequestHandlers, Requests, type Source, Routes, sleep, str,
} from "@agenthail/api";
import { type Book, changes, close, prune, report, touch } from "./model.ts";

const Stored = plugin("agenthail.requests").document("book", {
	version: 1,
	schema: obj({ id: str(), seq: int(), floor: int(), cards: arr(Card) }),
	initial: () => ({ id: "", seq: 0, floor: 0, cards: [] }),
	persist: true,
	checkpointWhen: (_value, _ops, { deltasSinceBase }) => deltasSinceBase >= 50,
});

const LIMIT_MS = 90_000;
/** Shorter than any proxy's or phone's patience. */
const WAIT_MS = 25_000;
const validAnswer = compile(obj({ key: str(), answer: Answer }));
const parseAnswer = (value: unknown) => (validAnswer.check(value) ? value : null);
// A card is stored, and an agent's own words may repeat what was typed: only whoever answered hears those.
const NOT_SENT = "The last answer wasn't sent.";
const UNSURE = "This may have arrived. Check the chat before answering again.";

export default defineFacet((host) => {
	host.serve(RequestHandlers, {
		compose: (table, { report: conflict }) => {
			const handlers = new Map<string, (typeof table)[number]["value"]>();
			for (const { plugin: from, value } of table)
				if (handlers.has(value.agent)) conflict({ message: `two plugins answer for ${value.agent}`, plugins: [from] });
				else handlers.set(value.agent, value);
			return handlers;
		},
	});
	host.serve(Requests, (_params, self) => {
		const book = self.document(Stored);
		const sources = self.writable<readonly Source[]>([]);
		const handlers = self.registry(RequestHandlers);
		// Kept in memory only: an answer can hold a secret.
		const attempts = new Map<string, { readonly id: string; readonly print: string }>();
		type Live = Parameters<Parameters<typeof self.onLive>[0]>[0];
		const { promise: live, resolve: started } = Promise.withResolvers<Live>();

		self.onLive(async (ctx) => {
			// An answer on its way when the core stopped: nobody heard what became of it.
			await self.tx(async (tx) => {
				const draft: Book = await tx.draft(book);
				if (draft.id === "") draft.id = crypto.randomUUID();
				for (const card of draft.cards) if (card.state === "sending") touch(draft, card, { state: "unsure", problem: UNSURE });
			}, ctx);
			started(ctx);
			// The answers below run in this context, so they outlive whoever sent them.
			for (;;) await sleep(3_600_000, ctx);
		});

		async function send(key: string, answer: Answer, ctx: Live): Promise<Outcome> {
			const card = book.value.cards.find((one) => one.key === key);
			const handler = card && handlers.value.get(card.agent);
			if (!card || card.state === "closed") return { kind: "gone", words: "This was already answered or withdrawn." };
			if (card.state === "sending") return { kind: "refused", words: "An answer is already on its way." };
			if (!handler) return { kind: "refused", words: `Nothing here can answer ${card.agent} right now.` };
			const problem = answerProblem(card.request, answer);
			if (problem) return { kind: "refused", words: problem };

			const claimed = await self.tx(async (tx) => {
				const draft: Book = await tx.draft(book);
				const mine = draft.cards.find((one) => one.key === key);
				if (!mine || (mine.state !== "open" && mine.state !== "unsure")) return false;
				touch(draft, mine, { state: "sending", problem: "" });
				return true;
			}, ctx);
			if (!claimed) return { kind: "refused", words: "Another answer got there first." };

			const print = JSON.stringify(answer);
			const last = attempts.get(key);
			const attempt = last?.print === print ? last : { id: crypto.randomUUID(), print };
			attempts.set(key, attempt);
			// Stopping doesn't wait for a reply; the next start marks the card unsure.
			const limit = AbortSignal.any([AbortSignal.timeout(LIMIT_MS), ...(ctx.abortSignal ? [ctx.abortSignal] : [])]);
			const doubted = card.state === "unsure";
			const late = new Promise<Told>((resolve) => limit.addEventListener("abort", () => resolve({ kind: "unsure", words: UNSURE })));
			const outcome = await Promise.race([
				late,
				// A handler that breaks may have sent it first.
				Promise.resolve()
					.then(() => handler.answer(card.request, answer, attempt.id, limit))
					.catch((): Told => ({ kind: "unsure", words: UNSURE })),
			]);
			if (ctx.abortSignal?.aborted) return { kind: "unsure", words: UNSURE };
			if (outcome.kind !== "unsure" || outcome.spent) attempts.delete(key);
			await self.tx(async (tx) => {
				const draft: Book = await tx.draft(book);
				const mine = draft.cards.find((one) => one.key === key);
				if (mine?.state !== "sending") return;
				if (outcome.kind === "taken" || outcome.kind === "gone") close(draft, mine);
				// Refusing this one says nothing about an earlier one that may have arrived.
				else touch(draft, mine, { state: outcome.kind === "unsure" || doubted ? "unsure" : "open", problem: outcome.kind === "unsure" || doubted ? UNSURE : NOT_SENT });
				prune(draft);
			}, ctx);
			return { kind: outcome.kind, words: outcome.words };
		}

		const read = (name: string, after: number) => ({
			book: book.value.id,
			...changes(book.value, name === book.value.id ? after : 0),
			sources: [...sources.value],
		});
		/** Waits for something newer than what the caller has, so it hears at once without asking over and over. */
		async function wait(name: string, after: number, heard: string, signal: AbortSignal) {
			const until = Date.now() + WAIT_MS;
			for (;;) {
				const news = read(name, after);
				const from = JSON.stringify(news.sources);
				if (news.whole || news.seq > after || from !== heard || signal.aborted || Date.now() > until) return news;
				await delay(50);
			}
		}
		self.contribute(Routes, [
			{
				at: "GET /requests",
				handle: async (request, signal) => {
					const query = new URL(request.url).searchParams;
					await live;
					return Response.json(await wait(query.get("book") ?? "", Number(query.get("after") ?? 0) || 0, query.get("sources") ?? "", signal));
				},
			},
			{
				at: "POST /requests/answer",
				handle: async (request) => {
					const said = parseAnswer(await request.json().catch(() => null));
					if (!said) return Response.json({ kind: "refused", words: "That isn't an answer." }, { status: 400 });
					return Response.json(await send(said.key, said.answer, await live));
				},
			},
		]);

		return {
			seq: self.derive([book], ([value]) => value.seq),
			open: self.derive([book], ([value]) => value.cards.filter(({ state }) => state !== "closed").sort((a, b) => a.request.since.localeCompare(b.request.since))),
			sources: self.derive([sources], ([value]) => [...value]),
			changes: async ({ book: name, after }: { book: string; after: number }) => read(name, after),
			answer: async ({ key, answer }: { key: string; answer: Answer }) => send(key, answer, await live),
			report: async (news: Report, ctx: Ctx) => {
				await self.tx(async (tx) => report(await tx.draft(book), news, () => crypto.randomUUID()), ctx);
				const held = new Set(book.value.cards.filter(({ state }) => state !== "closed").map(({ key }) => key));
				for (const key of attempts.keys()) if (!held.has(key)) attempts.delete(key);
				return null;
			},
			setSources: async ({ agent, sources: now }: { agent: string; sources: Source[] }) => {
				const next = [...sources.value.filter((one) => one.agent !== agent), ...now];
				if (JSON.stringify(next) !== JSON.stringify(sources.value)) sources.set(next);
				return null;
			},
		};
	});
});
