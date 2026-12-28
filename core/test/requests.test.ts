import { afterEach, expect, test } from "bun:test";
import { mkdir, mkdtemp, readFile, realpath, rm, stat, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { type Answer, answerProblem, answerWith, type Card, type Outcome, type Request, Requests } from "../src/api/index.ts";
import { startKernel } from "../src/kernel.ts";
import { type Book, changes, report, touch } from "../plugins/requests/model.ts";
import { type GoRequest, toDecision, toOutcome, toRequest } from "../plugins/agenthail-today/requests.ts";

const cleanups: (() => Promise<unknown>)[] = [];
afterEach(async () => {
	for (const cleanup of cleanups.splice(0).reverse()) await cleanup();
});

const approval = (chat: string, id: string): Request =>
	toRequest(chat, { id, kind: "approval", tool: "Bash", prompt: "Run it?", createdAt: "2026-12-26T10:00:00Z" });
const ALLOW = answerWith({ offer: "allow" });

async function start(answer: (request: Request, answer: Answer, attempt: string) => Promise<Outcome>, dir?: string) {
	if (!dir) {
		const made = await realpath(await mkdtemp(join(tmpdir(), "agenthail-core-")));
		cleanups.push(() => rm(made, { recursive: true, force: true }));
		dir = made;
	}
	// An agent added the way anyone would add one: a folder with two files.
	const mine = join(dir, "plugins", "test-agent");
	await mkdir(mine, { recursive: true });
	await writeFile(join(dir, "plugins", "package.json"), '{ "private": true, "type": "module", "chord": { "plugins": ["*"] } }');
	await writeFile(join(mine, "plugin.json"), '{ "name": "acme.test-agent", "title": "Test agent", "requires": ["agenthail.requests"] }');
	await writeFile(
		join(mine, "server.ts"),
		`import { defineFacet, RequestHandlers } from "@agenthail/api";
export default defineFacet((_host, self) => self.contribute(RequestHandlers, { agent: "test", answer: (...all) => globalThis.testAnswer(...all) }));`,
	);
	(globalThis as { testAnswer?: unknown }).testAnswer = answer;
	process.env.AGENTHAIL_CORE_HOME = dir;
	const problems: string[] = [];
	const kernel = await startKernel({
		roots: [fileURLToPath(new URL("../plugins", import.meta.url)), join(dir, "plugins")],
		data: join(dir, "core.sqlite"),
		off: ["agenthail-today"],
		onProblem: ({ message }) => problems.push(message),
	});
	let open = true;
	const close = async () => {
		if (open) await kernel.close();
		open = false;
	};
	cleanups.push(close);
	const requests = await kernel.host.get(Requests, {}, kernel.context);
	const tell = (chat: string, ids: string[], whole = true, from = requests.seq.value) =>
		requests.report({ agent: "test", place: "", covers: whole ? "chat" : "nothing", chat, from, requests: ids.map((id) => approval(chat, id)) }, kernel.context);
	const say = (key: string, one: Answer = ALLOW) => requests.answer({ key, answer: one }, kernel.context);
	return { kernel, requests, tell, say, close, dir, problems };
}

const taken: Outcome = { kind: "taken", words: "" };

test("an answer closes its request once, however often it is pressed", async () => {
	let calls = 0;
	const { requests, tell, say, problems } = await start(async () => {
		calls += 1;
		await Bun.sleep(10);
		return taken;
	});
	await tell("a", ["1"]);
	const key = requests.open.value[0]!.key;
	const said = await Promise.all([say(key), say(key), say(key)]);
	expect(said.filter(({ kind }) => kind === "taken").length).toBe(1);
	expect(calls).toBe(1);
	expect((await say(key)).kind).toBe("gone");
	expect(requests.open.value).toEqual([]);
	expect(problems).toEqual([]);
});

test("one that may have arrived keeps its mark, and the same answer again is the same attempt", async () => {
	const attempts: string[] = [];
	const replies: Outcome[] = [{ kind: "unsure", words: "dropped" }, { kind: "refused", words: "not running" }, { kind: "unsure", words: "dropped" }, taken];
	const { requests, tell, say } = await start(async (_request, _answer, attempt) => {
		attempts.push(attempt);
		return replies.shift()!;
	});
	await tell("a", ["1"]);
	const key = requests.open.value[0]!.key;
	await say(key);
	expect(requests.open.value[0]).toMatchObject({ state: "unsure" });
	await say(key);
	expect(requests.open.value[0]?.state).toBe("unsure");
	await say(key);
	await say(key, answerWith({ offer: "deny" }));
	expect(attempts[1]).toBe(attempts[0]!);
	expect(attempts[3]).not.toBe(attempts[2]!);
});

test("a handler that breaks may have sent it", async () => {
	const { requests, tell, say, problems } = await start(async () => {
		throw new Error("secret words");
	});
	await tell("a", ["1"]);
	const said = await say(requests.open.value[0]!.key);
	expect([said, problems]).toMatchObject([{ kind: "unsure" }, []]);
	expect(JSON.stringify(requests.open.value)).not.toContain("secret words");
});

test("a restart keeps the cards, marks the one being sent, and stores no answer", async () => {
	const first = await start(() => new Promise(() => {}));
	await first.tell("a", ["1", "2"]);
	const [one, two] = first.requests.open.value;
	void first.say(one!.key, answerWith({ offer: "deny", note: "hunter2-words" })).catch(() => {});
	while (first.requests.open.value[0]?.state !== "sending") await Bun.sleep(2);
	await first.close();
	for (const file of ["core.sqlite", "core.sqlite-wal"]) expect(await readFile(join(first.dir, file), "latin1").catch(() => "")).not.toContain("hunter2-words");
	const again = await start(async () => taken, first.dir);
	while (again.requests.open.value[0]?.state !== "unsure") await Bun.sleep(2);
	expect(again.requests.open.value.map(({ key, state }) => [key, state])).toEqual([[one!.key, "unsure"], [two!.key, "open"]]);
});

test("a reader that was away gets what it missed, or everything", async () => {
	const { kernel, requests, tell, say } = await start(async () => taken);
	await tell("a", ["1", "2"]);
	const seen = await requests.changes({ book: "", after: 0 }, kernel.context);
	expect([seen.whole, seen.cards.length]).toEqual([true, 2]);
	await say(seen.cards[0]!.key);
	const next = await requests.changes({ book: seen.book, after: seen.seq }, kernel.context);
	expect([next.whole, next.cards.map(({ state, request }) => [state, request.title])]).toEqual([false, [["closed", ""]]]);
	expect((await requests.changes({ book: "another", after: next.seq }, kernel.context)).whole).toBe(true);
});

// Reads that start and land in any order, against what the agents really hold.
test("in any order, nothing is lost, revived or shown twice, and readers agree", () => {
	for (let seed = 1; seed <= 300; seed++) {
		let state = seed;
		const roll = (n: number) => (state = (state * 48271) % 2147483647) % n;
		const book: Book = { id: "b", seq: 0, floor: 0, cards: [] };
		const real = new Map([["a", new Set<string>()], ["b", new Set<string>()]]);
		const reads: Parameters<typeof report>[1][] = [];
		const ended = new Set<string>();
		let made = 0;
		const newKey = () => `k${++made}`;
		const reader = { seq: 0, cards: new Map<string, Card>() };
		const follow = () => {
			const news = changes(book, reader.seq);
			if (news.whole) reader.cards.clear();
			for (const card of news.cards) card.state === "closed" ? reader.cards.delete(card.key) : reader.cards.set(card.key, structuredClone(card));
			reader.seq = news.seq;
		};
		const read = (chat: string, whole: boolean) => {
			const ids = [...real.get(chat)!].filter(() => whole || roll(3) > 0);
			return { agent: "test", place: "", covers: whole ? ("chat" as const) : ("nothing" as const), chat, from: book.seq, requests: ids.map((id) => approval(chat, id)) };
		};
		for (let step = 0; step < 120; step++) {
			const chat = roll(2) ? "a" : "b";
			const open = book.cards.filter((card) => card.state !== "closed");
			const card = open[roll(Math.max(1, open.length))];
			switch (roll(6)) {
				case 0: real.get(chat)!.add(`q${roll(1000) + step * 1000}`); break;
				case 1: reads.push(read(chat, roll(2) === 0)); break;
				case 2: if (reads.length) report(book, reads.splice(roll(reads.length), 1)[0]!, newKey); break;
				case 3: if (card?.state === "open") touch(book, card, { state: "sending" }); break;
				case 4:
					if (card?.state === "sending") {
						const kind = roll(3);
						if (kind < 2) real.get(card.request.chat)!.delete(card.request.id);
						if (kind === 0) ended.add(card.key);
						touch(book, card, { state: kind === 0 ? "closed" : kind === 1 ? "unsure" : "open" });
					}
					break;
				case 5: follow(); break;
			}
			for (const one of book.cards) if (ended.has(one.key) && one.state !== "closed") throw new Error(`seed ${seed}: an answered request came back`);
			const names = book.cards.map(({ request }) => `${request.chat} ${request.id}`);
			if (new Set(names).size !== names.length) throw new Error(`seed ${seed}: a request is there twice`);
		}
		for (const card of book.cards) if (card.state === "sending") touch(book, card, { state: "unsure" });
		for (const chat of ["a", "b"]) report(book, read(chat, true), newKey);
		follow();
		const shown = (cards: Iterable<Card>) => [...cards].filter((card) => card.state !== "closed").map(({ request }) => `${request.chat} ${request.id}`).sort();
		const truth = [...real].flatMap(([chat, ids]) => [...ids].map((id) => `${chat} ${id}`)).sort();
		expect([seed, shown(book.cards)]).toEqual([seed, truth]);
		expect([seed, shown(reader.cards.values())]).toEqual([seed, truth]);
	}
});

test("an attempt the service has settled isn't repeated, and its words aren't stored", async () => {
	const attempts: string[] = [];
	const { requests, tell, say } = await start(async (_request, _answer, attempt) => {
		attempts.push(attempt);
		return { kind: "unsure", words: "not a value: hunter2", spent: true };
	});
	await tell("a", ["1"]);
	const { key } = requests.open.value[0]!;
	expect((await say(key)).words).toContain("hunter2");
	await say(key);
	expect(attempts[0]).not.toBe(attempts[1]!);
	expect(JSON.stringify(requests.open.value)).not.toContain("hunter2");
});

const go = (part: Partial<GoRequest>): GoRequest => ({ id: "1", kind: "approval", createdAt: "", ...part });

test("each request offers what its agent takes", () => {
	const claude = toRequest("a", go({ tool: "Bash", alwaysAllow: true }));
	const codex = toRequest("a", go({ tool: "Bash", alwaysAllow: true, alwaysDeny: true, stoppable: true, noReason: true }));
	const acp = toRequest("a", go({ tool: "Edit", stoppable: true, noReason: true, noAllow: true }));
	expect([claude.offers, codex.offers, acp.offers]).toEqual([["allow", "always", "deny"], ["allow", "always", "deny", "never", "stop"], ["deny", "stop"]]);
	const why = answerWith({ offer: "deny", note: "not that folder" });
	expect(answerProblem(claude, why)).toBeNull();
	expect(toDecision(claude, why)).toEqual({ choices: ["reply"], message: "not that folder" });
	expect(answerProblem(codex, why)).not.toBeNull();
	expect(answerProblem(acp, ALLOW)).not.toBeNull();
});

test("typed words are never dropped without saying so", () => {
	const options = [{ id: "o0", label: "Main" }, { id: "o1", label: "Dev" }];
	const ask = toRequest("a", go({ kind: "ask", questions: [{ question: "Branch?", options }, { question: "Name?" }] }));
	expect(answerProblem(ask, answerWith({ answers: [{ question: "Branch?", picks: ["o0"], words: "but later" }] }))).toContain("not both");
	const main = { question: "Branch?", picks: ["o0"], words: "" };
	const both = answerWith({ answers: [main, { question: "Name?", picks: [], words: "x" }], note: "thanks" });
	expect(answerProblem(ask, both)).toBeNull();
	expect(toDecision(ask, both)).toEqual({ choices: ["o0"], answers: { "Name?": "x" }, message: "thanks" });
	const question = toRequest("a", go({ kind: "question", questions: [{ question: "Branch?", options }, { question: "Name?" }] }));
	expect(answerProblem(question, answerWith({ answers: [main] }))).toContain("Name?");
	expect(toRequest("a", go({ kind: "question", tool: "request_user_input", questions: [{ question: "Key?" }] })).questions[0]?.secret).toBe(true);
});

test("a reply is only a refusal when nothing can have arrived", () => {
	const kind = (status: number, code = "", message = "") => toOutcome(status, { error: { code, message } }).kind;
	expect([toOutcome(200, {}).kind, toOutcome(200, { status: "submitted" }).kind]).toEqual(["taken", "unsure"]);
	expect([kind(409, "stale"), kind(409, "action_outcome_unknown"), kind(504), kind(400), kind(502, "bad_gateway", "no confirmation from Codex of the answer to 1"), kind(502, "bad_gateway", "thread/read: timed out")]).toEqual(
		["gone", "unsure", "unsure", "refused", "unsure", "refused"]);
	const lost = (message: string) => kind(502, "bad_gateway", message);
	expect(["delivery outcome is unknown: the Claude host did not answer: EOF", "delivery outcome is unknown: the ACP host did not confirm respond: EOF"].map(lost)).toEqual(["unsure", "unsure"]);
	expect(["the Claude host running session a did not answer: the Claude host did not answer: context deadline exceeded", "thread/read: context deadline exceeded", "context deadline exceeded"].map(lost)).toEqual(["refused", "refused", "refused"]);
});

test("the app hears of a change at once, answers over the same door, and nobody else gets in", async () => {
	const { requests, tell, dir, close } = await start(async () => taken);
	const file = join(dir, "door.json");
	while (!(await Bun.file(file).exists())) await Bun.sleep(2);
	const { url, token } = await Bun.file(file).json();
	expect((await stat(file)).mode & 0o777).toBe(0o600);
	const headers = { authorization: `Bearer ${token}` };
	expect((await fetch(`${url}/requests`)).status).toBe(401);
	expect((await fetch(`${url}/nothing`, { headers })).status).toBe(404);
	const first = await (await fetch(`${url}/requests`, { headers })).json();
	const next = (from: { book: string; seq: number; sources: unknown }) =>
		fetch(`${url}/requests?${new URLSearchParams({ book: from.book, after: String(from.seq), sources: JSON.stringify(from.sources) })}`, { headers }).then((reply) => reply.json());
	await tell("a", ["1"]);
	const one = await next(first);
	const waiting = next(one);
	await tell("a", ["1", "2"]);
	const two = await waiting;
	expect([one.cards.length, two.whole, two.cards.map((card: Card) => card.request.id)]).toEqual([1, false, ["2"]]);
	const post = (body: unknown) => fetch(`${url}/requests/answer`, { method: "POST", headers, body: JSON.stringify(body) });
	expect((await post({ key: one.cards[0].key, answer: { offer: "allow" } })).status).toBe(400);
	expect(await (await post({ key: one.cards[0].key, answer: ALLOW })).json()).toEqual(taken);
	expect(requests.open.value.map(({ request }) => request.id)).toEqual(["2"]);
	await close();
	expect(await Bun.file(file).exists()).toBe(false);
});

test("a form takes only what its fields take, and can be left blank", () => {
	const form = toRequest("a", go({ kind: "input", elicitation: { mode: "form", message: "Setup", fields: [{ name: "port", type: "integer" }, { name: "env", type: "string", options: [{ value: "dev", label: "Dev" }] }] } }));
	const fill = (field: string, value: string | number) => answerProblem(form, answerWith({ offer: "allow", values: [{ field, value }] }));
	expect([fill("port", 80), fill("env", "dev"), fill("env", "")]).toEqual([null, null, null]);
	expect([fill("port", "80"), fill("env", "prod"), fill("other", "x")].every((problem) => problem !== null)).toBe(true);
	expect(toDecision(form, ALLOW)).toEqual({ choices: ["allow"], content: {} });
	expect(toDecision(form, answerWith({ offer: "allow", values: [{ field: "env", value: "" }] }))).toEqual({ choices: ["allow"], content: {} });
	const link = toRequest("a", go({ kind: "input", elicitation: { mode: "url", url: "https://x.test" } }));
	expect(toDecision(link, ALLOW)).toEqual({ choices: ["allow"] });
});

test("a note goes only where the agent will see it", () => {
	const questions = [{ question: "Where?", options: [{ id: "o0", label: "Dev" }] }];
	const noted = answerWith({ answers: [{ question: "Where?", picks: ["o0"], words: "" }], note: "staging only" });
	expect(answerProblem(toRequest("a", go({ kind: "question", questions })), noted)).toContain("note");
	expect(answerProblem(toRequest("a", go({ kind: "ask", questions })), noted)).toBeNull();
	const no = answerWith({ offer: "deny", note: "not now" });
	expect(answerProblem(toRequest("a", go({ kind: "question", questions })), no)).toBeNull();
	expect(answerProblem(toRequest("a", go({ kind: "question", noReason: true, questions })), no)).not.toBeNull();
	const codex = (secret: boolean) => toRequest("a", go({ kind: "ask", questions: [{ ...questions[0]!, secret }, { question: "Why?", secret: false }] }));
	expect(answerProblem(codex(false), noted)).toContain("Why?");
	expect(answerProblem(codex(true), noted)).toContain("Codex");
});
