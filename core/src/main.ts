// Starts the kernel on the built-in plugins and prints the sessions as they change; Ctrl-C stops it.
import { mkdir } from "node:fs/promises";
import { homedir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { NeedsYou, Requests, Sessions } from "./api/index.ts";
import { startKernel } from "./kernel.ts";

// What agents ask is for this person alone.
process.umask(0o077);
const home = process.env.AGENTHAIL_CORE_HOME ?? join(homedir(), ".agenthail", "core");
await mkdir(home, { recursive: true, mode: 0o700 });
process.env.AGENTHAIL_CORE_HOME = home;
const kernel = await startKernel({
	roots: [fileURLToPath(new URL("../plugins", import.meta.url))],
	data: join(home, "core.sqlite"),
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
const stop = async () => {
	if (stopping) return;
	stopping = true;
	// Whatever is still open, it doesn't outlive the app for long.
	setTimeout(() => process.exit(1), 5_000);
	await kernel.close();
	process.exit(0);
};
for (const signal of ["SIGINT", "SIGTERM"] as const) process.on(signal, stop);
// Started by the app, it goes when the app does, which closes its input.
if (process.env.AGENTHAIL_CORE_FOLLOW) {
	process.stdin.on("end", stop).on("close", stop).resume();
}
