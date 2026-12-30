import { afterEach, expect, test, sleep } from "./kit.ts";
import { chmod, cp, mkdtemp, readFile, realpath, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { NeedsYou, Plugins, Sessions } from "../core/api/index.ts";
import { type Problem, startKernel } from "../core/kernel.ts";

const ROWS = [
	{ id: "a", surface: "claude", alias: "lead", status: "busy", lastActive: "2026-12-23T10:00:00Z", project: { displayName: "rune" } },
	{ id: "b", surface: "codex", name: "Fix the build", status: "idle", lastActive: "2026-12-23T11:00:00Z", attention: { kind: "question", reason: "Which branch?" } },
];

const cleanups: (() => Promise<unknown>)[] = [];
afterEach(async () => {
	for (const cleanup of cleanups.splice(0).reverse()) await cleanup();
	delete process.env.AGENTHAIL_BIN;
});

/** The kernel on a copy of the built-in plugins, reading a stand-in for today's Agenthail. */
async function start(off: readonly string[] = []) {
	const dir = await realpath(await mkdtemp(join(tmpdir(), "agenthail-core-")));
	cleanups.push(() => rm(dir, { recursive: true, force: true }));
	const root = join(dir, "plugins");
	await cp(fileURLToPath(new URL("../plugins", import.meta.url)), root, { recursive: true });
	const bin = join(dir, "agenthail");
	await writeFile(bin, `#!/bin/sh\ncat <<'JSON'\n${JSON.stringify({ sessions: ROWS })}\nJSON\n`);
	await chmod(bin, 0o755);
	process.env.AGENTHAIL_BIN = bin;
	// Never the service running on this computer.
	process.env.AGENTHAIL_URL = "http://127.0.0.1:1";
	process.env.AGENTHAIL_CORE_HOME = dir;
	const problems: Problem[] = [];
	const kernel = await startKernel({ builtIn: root, home: dir, off, onProblem: (problem) => problems.push(problem) });
	cleanups.push(() => kernel.close());
	return { kernel, root, problems };
}

async function until(ready: () => boolean): Promise<void> {
	const end = Date.now() + 10_000;
	while (!ready()) {
		if (Date.now() > end) throw new Error("timed out");
		await sleep(5);
	}
}

test("lists every agent's sessions, newest first, and what waits on a person", async () => {
	const { kernel, problems } = await start();
	const sessions = await kernel.host.get(Sessions, {}, kernel.context);
	const needs = await kernel.host.get(NeedsYou, {}, kernel.context);
	await until(() => sessions.all.value.length === 2);
	expect(sessions.all.value.map(({ title, state, place }) => [title, state, place])).toEqual([
		["Fix the build", "idle", null],
		["@lead", "working", "rune"],
	]);
	expect(needs.waiting.value.map(({ request }) => request)).toEqual(["Which branch?"]);
	expect(problems).toEqual([]);
});

test("a changed plugin takes over while its readers stay connected", async () => {
	const { kernel, root, problems } = await start();
	const needs = await kernel.host.get(NeedsYou, {}, kernel.context);
	await until(() => needs.waiting.value.length === 1);
	const file = join(root, "needs-you", "server.ts");
	const source = await readFile(file, "utf8");
	await writeFile(file, source.replace("session.request !== null", 'session.state === "working"'));
	expect(needs.waiting.value[0]?.title).toBe("Fix the build");
	await kernel.apply();
	await until(() => needs.waiting.value[0]?.title === "@lead");
	expect(problems).toEqual([]);
});

test("a plugin that breaks keeps running its old code", async () => {
	const { kernel, root } = await start();
	const needs = await kernel.host.get(NeedsYou, {}, kernel.context);
	await until(() => needs.waiting.value.length === 1);
	await writeFile(join(root, "needs-you", "server.ts"), "export default nonsense(");
	await kernel.apply();
	expect(needs.waiting.value.map(({ title }) => title)).toEqual(["Fix the build"]);
	const plugins = await kernel.host.get(Plugins, {}, kernel.context);
	expect(plugins.all.value.find(({ name }) => name === "agenthail.needs-you")?.problem === null).toBe(false);
});

test("the core runs with every optional plugin off", async () => {
	const { kernel, problems } = await start(["agenthail-today", "needs-you"]);
	const sessions = await kernel.host.get(Sessions, {}, kernel.context);
	expect(sessions.all.value).toEqual([]);
	expect(problems).toEqual([]);
});
