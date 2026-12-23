// Starts the kernel on the built-in plugins and prints the sessions as they change; Ctrl-C stops it.
import { fileURLToPath } from "node:url";
import { NeedsYou, Sessions } from "./api/index.ts";
import { startKernel } from "./kernel.ts";

const kernel = await startKernel({
	roots: [fileURLToPath(new URL("../plugins", import.meta.url))],
	onProblem: ({ plugin, message }) => console.error(plugin ?? "kernel", message),
});
const sessions = await kernel.host.get(Sessions, {}, kernel.context);
const needs = await kernel.host.get(NeedsYou, {}, kernel.context);
const show = () => {
	const working = sessions.all.value.filter(({ state }) => state === "working").length;
	console.log(`${sessions.all.value.length} sessions, ${working} working, ${needs.waiting.value.length} need you`);
};
const watch = await sessions.all.watch(kernel.context);
watch.start(async () => show());
process.on("SIGINT", async () => {
	await kernel.close();
	process.exit(0);
});
