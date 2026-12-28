// The bridge to today's service, against a stand-in for it.
import { afterEach, expect, test } from "bun:test";
import { mkdtemp, realpath, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { answerWith, Requests } from "../src/api/index.ts";
import { startKernel } from "../src/kernel.ts";

type Row = Record<string, unknown>;
const ask = (sessionId: string, id: string): Row => ({
	key: `ask:${id}`, group: "waiting", kind: "ask", reason: "", sessionId,
	requests: [{ id, kind: "ask", title: "Which?", createdAt: "2026-12-26T10:00:00Z", questions: [{ question: "Which?", options: [{ id: "o0", label: "A" }] }] }],
});
const stop = (sessionId: string, turn: string): Row => ({ key: `turn:${turn}`, group: "waiting", kind: "turn", reason: "Your turn", sessionId, since: "2026-12-26T09:00:00Z" });

const cleanups: (() => unknown)[] = [];
afterEach(async () => {
	for (const cleanup of cleanups.splice(0).reverse()) await cleanup();
});

async function start() {
	const service = {
		/** What each computer lists. */
		lists: { "": [], forge: [] } as Record<string, Row[]>,
		/** What each chat asks when read by itself; none: no such chat. */
		own: {} as Record<string, unknown>,
		hosts: [{ id: "forge", name: "forge", state: "connected" }],
		acts: [] as Row[],
		hang: false,
		fail: "",
	};
	const server = Bun.serve({
		hostname: "127.0.0.1",
		port: 0,
		async fetch(request) {
			const url = new URL(request.url);
			if (url.pathname === "/api/v1/hosts") return Response.json({ host: { id: "me", name: "mini" }, hosts: service.hosts });
			if (url.pathname === "/api/v1/decisions") {
				const host = url.searchParams.get("host") ?? "";
				if (host && service.hang) await Bun.sleep(3_000);
				return Response.json({ decisions: service.lists[host] });
			}
			if (url.pathname === "/api/v1/requests") {
				const own = service.own[url.searchParams.get("sessionId")!];
				if (own === 400) return Response.json({ error: { code: "invalid_request", message: "this session's requests are not answered through Agenthail" } }, { status: 400 });
				return own ? Response.json(own) : Response.json({ error: { code: "not_found", message: "session not found" } }, { status: 404 });
			}
			service.acts.push({ ...((await request.json()) as Row), key: request.headers.get("idempotency-key") });
			return service.fail ? Response.json({ error: { code: "bad_gateway", message: service.fail } }, { status: 502 }) : Response.json({ ok: true });
		},
	});
	const dir = await realpath(await mkdtemp(join(tmpdir(), "agenthail-core-")));
	await writeFile(join(dir, "token"), "test");
	await writeFile(join(dir, "agenthail"), '#!/bin/sh\ncat "$(dirname "$0")/sessions.json"\n', { mode: 0o755 });
	const sessions = (rows: Row[]) => writeFile(join(dir, "sessions.json"), JSON.stringify({ sessions: rows }));
	await sessions([]);
	const env = { AGENTHAIL_CORE_HOME: dir, AGENTHAIL_URL: server.url.origin, AGENTHAIL_TOKEN_FILE: join(dir, "token"), AGENTHAIL_BIN: join(dir, "agenthail"), AGENTHAIL_READ_EVERY_MS: "20" };
	Object.assign(process.env, env);
	const kernel = await startKernel({
		roots: [fileURLToPath(new URL("../plugins", import.meta.url))],
		data: join(dir, "core.sqlite"),
		onProblem: ({ message }) => console.error(message),
	});
	cleanups.push(async () => {
		await kernel.close();
		await server.stop(true);
		await rm(dir, { recursive: true, force: true });
		for (const name of Object.keys(env)) delete process.env[name];
	});
	const requests = await kernel.host.get(Requests, {}, kernel.context);
	const shown = () => requests.open.value.map(({ request }) => `${request.chat} ${request.kind}`).sort();
	const settle = async (want: string[]) => {
		for (let i = 0; i < 400 && JSON.stringify(shown()) !== JSON.stringify(want); i++) await Bun.sleep(5);
		expect(shown()).toEqual(want);
	};
	return { service, kernel, requests, settle, sessions };
}

test("shows what every paired computer asks, and says which can't be reached", async () => {
	const { service, requests, settle } = await start();
	service.lists[""] = [ask("a", "1")];
	service.lists.forge = [ask("forge::b", "2"), stop("forge::c", "t1")];
	await settle(["a question", "forge::b question", "forge::c stop"]);
	while (requests.sources.value[0]?.problem !== null) await Bun.sleep(5);
	expect(requests.sources.value.map(({ name, problem }) => [name, problem])).toEqual([["mini", null], ["forge", null]]);
	service.hosts[0]!.state = "unreachable";
	while (requests.sources.value[1]?.problem === null) await Bun.sleep(5);
	await settle(["a question", "forge::b question", "forge::c stop"]);
	service.hosts = [];
	await settle(["a question"]);
});

test("a question missing from the list stays until its own chat says it's gone", async () => {
	const { service, settle, requests } = await start();
	const one = ask("a", "1");
	service.lists[""] = [one];
	service.own.a = { requests: [], providerError: "timed out" };
	await settle(["a question"]);
	service.lists[""] = [];
	while (requests.sources.value[0]?.problem !== "timed out") await Bun.sleep(5);
	await settle(["a question"]);
	service.own.a = { requests: [] };
	await settle([]);
});

test("a chat that moves to another computer keeps its cards, and answers go to where it is", async () => {
	const { service, kernel, requests, settle } = await start();
	service.lists[""] = [ask("a", "1"), stop("a", "t1")];
	await settle(["a question", "a stop"]);
	const keys = requests.open.value.map(({ key }) => key).sort();
	service.lists.forge = [ask("forge::a", "1"), stop("forge::a", "t1")];
	service.lists[""] = [];
	await settle(["forge::a question", "forge::a stop"]);
	expect(requests.open.value.map(({ key }) => key).sort()).toEqual(keys);
	const card = requests.open.value.find(({ request }) => request.kind === "question")!;
	service.lists.forge = [stop("forge::a", "t1")];
	const answer = answerWith({ answers: [{ question: "Which?", picks: ["o0"], words: "" }] });
	expect((await requests.answer({ key: card.key, answer }, kernel.context)).kind).toBe("taken");
	expect(service.acts).toMatchObject([{ action: "respond", sessionId: "forge::a", requestId: "1", decision: { choices: ["o0"] } }]);
	await settle(["forge::a stop"]);
});

test("setting a stopped chat aside never sets aside something newer", async () => {
	const { service, kernel, requests, settle } = await start();
	const aside = answerWith({ offer: "dismiss" });
	service.lists[""] = [stop("a", "t1"), { ...stop("b", ""), key: "parked:repo:x/y:W12", kind: "parked", workItem: "W12" }];
	await settle(["a stop", "b stop"]);
	const [a, b] = ["a", "b"].map((chat) => requests.open.value.find(({ request }) => request.chat === chat)!.key);
	service.lists[""] = [stop("a", "t2"), service.lists[""]![1]!];
	expect((await requests.answer({ key: a!, answer: aside }, kernel.context)).kind).toBe("gone");
	expect(service.acts).toEqual([]);
	expect((await requests.answer({ key: b!, answer: aside }, kernel.context)).kind).toBe("taken");
	expect(service.acts).toMatchObject([{ action: "dismiss-decision", workItem: "W12", host: "" }]);
});

test("a chat that stops again under the same key is another stop", async () => {
	const { service, kernel, requests, settle } = await start();
	const failed = (since: string) => ({ ...stop("a", ""), key: "stopped:a", kind: "stopped", reason: "It failed", since });
	service.lists[""] = [failed("2026-12-26T09:00:00Z")];
	await settle(["a stop"]);
	const { key } = requests.open.value[0]!;
	service.lists[""] = [failed("2026-12-26T09:30:00Z")];
	expect((await requests.answer({ key, answer: answerWith({ offer: "dismiss" }) }, kernel.context)).kind).toBe("gone");
	expect(service.acts).toEqual([]);
	while (requests.open.value[0]?.key === key || !requests.open.value[0]) await Bun.sleep(5);
	await settle(["a stop"]);
});

test("a prompt only its terminal can answer is shown, and says so", async () => {
	const { service, kernel, requests, settle, sessions } = await start();
	service.lists[""] = [ask("a", "1")];
	service.own.a = { requests: (ask("a", "1") as { requests: unknown[] }).requests };
	await settle(["a question"]);
	const row = { id: "a", surface: "claude", status: "busy", lastActive: "" };
	await sessions([{ ...row, waitingOn: { kind: "approval", id: "w1", since: "2026-12-26T11:00:00Z" } }]);
	await settle(["a approval", "a question"]);
	const card = requests.open.value.find(({ request }) => request.kind === "approval")!;
	expect((await requests.answer({ key: card.key, answer: answerWith({ offer: "allow" }) }, kernel.context)).words).toContain("where the chat runs");
	await sessions([row]);
	await settle(["a question"]);
	await sessions([{ ...row, id: "b", waitingOn: { kind: "approval", id: "w2", since: "" } }]);
	service.own.b = 400;
	await settle(["a question", "b approval"]);
	await sessions([row]);
	await settle(["a question"]);
});

test("a slow computer holds up no other", async () => {
	const { service, settle } = await start();
	service.hang = true;
	await Bun.sleep(50);
	service.lists[""] = [ask("a", "1")];
	await settle(["a question"]);
});

test("a chat that is asking something nobody can read is said to be", async () => {
	const { service, requests, settle, sessions } = await start();
	service.own["forge::a"] = { requests: [], providerError: "Codex didn't say what it asks" };
	await sessions([{ id: "forge::a", surface: "codex", status: "busy", lastActive: "", attention: { kind: "request", reason: "Answer in Agenthail" } }]);
	while (!requests.sources.value.some(({ name, problem }) => name === "forge" && problem?.includes("Codex"))) await Bun.sleep(5);
	service.own["forge::a"] = { requests: [{ id: "9", kind: "approval", tool: "Bash", createdAt: "" }] };
	await settle(["forge::a approval"]);
});

test("a chat list that can't be read isn't taken for nothing waiting", async () => {
	const { requests, sessions } = await start();
	const problem = () => requests.sources.value[0]?.problem;
	while (problem() !== null) await Bun.sleep(5);
	await sessions(null as never);
	while (problem() !== "The list of chats couldn't be read.") await Bun.sleep(5);
	await sessions([]);
	while (problem() !== null) await Bun.sleep(5);
});

test("an answer nobody confirmed is free again when its question is still asked", async () => {
	const { service, kernel, requests, settle } = await start();
	const one = ask("a", "1");
	service.lists[""] = [one];
	service.own.a = { requests: one.requests };
	service.fail = "no confirmation from Codex of the answer to 1";
	await settle(["a question"]);
	const { key } = requests.open.value[0]!;
	const answer = () => requests.answer({ key, answer: answerWith({ answers: [{ question: "Which?", picks: ["o0"], words: "" }] }) }, kernel.context);
	expect((await answer()).kind).toBe("refused");
	expect(requests.open.value[0]?.state).toBe("open");
	service.own.a = { requests: [], providerError: "timed out" };
	expect((await answer()).kind).toBe("unsure");
	expect(new Set(service.acts.map(({ key: attempt }) => attempt)).size).toBe(2);
});
