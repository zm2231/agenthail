// Starts the kernel on the built-in plugins and prints the sessions as they change; Ctrl-C stops it.
import { mkdir } from "node:fs/promises";
import { homedir } from "node:os";
import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { setTimeout as delay } from "node:timers/promises";
import { fileURLToPath } from "node:url";
import { NeedsYou, Requests, Sessions } from "./api/index.ts";
import { readProjects } from "./projects.ts";
import { startKernel } from "./kernel.ts";

// What agents ask is for this person alone.
process.umask(0o077);
// Nor for a proxy: what is on this computer is reached directly.
for (const name of ["NO_PROXY", "no_proxy"]) process.env[name] = [process.env[name], "127.0.0.1", "localhost"].filter(Boolean).join(",");
const home = process.env.AGENTHAIL_CORE_HOME ?? join(homedir(), ".agenthail", "core");
await mkdir(home, { recursive: true, mode: 0o700 });
process.env.AGENTHAIL_CORE_HOME = home;
// Two would share one book and one door. The system lets go of the lock however this ends.
const lock = new DatabaseSync(join(home, "lock.sqlite"));
try {
	// Two starting at once can each stand in the other's way, so wait a moment for one to win.
	lock.exec("PRAGMA busy_timeout = 1000");
	lock.exec("BEGIN EXCLUSIVE");
} catch {
	console.error("The core is already running.");
	process.exit(3);
}
const kernel = await startKernel({
	roots: [fileURLToPath(new URL("../plugins", import.meta.url))],
	home,
	own: process.env.AGENTHAIL_PLUGINS ?? join(homedir(), ".agenthail", "plugins"),
	projects: () => readProjects(join(home, "projects.json")),
	onProblem: ({ plugin, message }) => console.error(plugin ?? "kernel", message),
});
const sessions = await kernel.host.get(Sessions, {}, kernel.context);
const needs = await kernel.host.get(NeedsYou, {}, kernel.context);
const requests = await kernel.host.get(Requests, {}, kernel.context);
const show = () => {
	const working = sessions.all.value.filter(({ state }) => state === "working").length;
	console.log(`${sessions.all.value.length} sessions, ${working} working, ${needs.waiting.value.length} need you, ${requests.open.value.length} questions`);
};
const watch = await sessions.all.watch(kernel.context);
watch.start(async () => show());
let stopping = false;
// Edits are taken up as they're saved, and new plugins and projects within a minute.
void (async () => {
	for (let turn = 1; !stopping; turn++) {
		await delay(500);
		if (stopping) return;
		const moved = turn % 120 === 0 && (await kernel.look());
		if (moved || kernel.changed().length > 0) await kernel.apply().catch((error) => console.error("apply", error));
	}
})();
const stop = async () => {
	if (stopping) return;
	stopping = true;
	// Whatever is still open, it doesn't outlive the app for long.
	setTimeout(() => process.exit(1), 5_000);
	await kernel.close();
	// Held to the end by being used here: a database nothing uses any more is closed, and its lock with it.
	lock.close();
	process.exit(0);
};
for (const signal of ["SIGINT", "SIGTERM"] as const) process.on(signal, stop);
// Started by the app, it goes when the app does, which closes its input.
if (process.env.AGENTHAIL_CORE_FOLLOW) {
	process.stdin.on("end", stop).on("close", stop).resume();
}
