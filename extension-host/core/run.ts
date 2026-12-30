// The kernel as the extension host runs it, and what the background service asks of it.
import { mkdirSync } from "node:fs";
import { readFile, writeFile } from "node:fs/promises";
import { join } from "node:path";
import { setTimeout as delay } from "node:timers/promises";
import { fileURLToPath } from "node:url";
import { type Change, change, Kept, LedgerSteps, type Part, Parts, pathTo, type Place, type Step, switchName } from "./api/index.ts";
import type { Project } from "./folders.ts";
import { here } from "./here.ts";
import { startKernel } from "./kernel.ts";

/** Until the app's lists come from here, nothing reads the service for them. */
const NOT_YET = ["agenthail-today", "requests", "sessions", "needs-you", "door"];
const WAIT_MS = 20_000;

export async function run(home: string, log: (words: string) => void) {
	mkdirSync(home, { recursive: true, mode: 0o700 });
	const own = join(home, "..", "plugins");
	const projectsFile = join(home, "projects.json");
	/** The service says which projects there are. Until it has, those it last named stand. */
	let projects: readonly Project[] = await readFile(projectsFile, "utf8").then((text) => JSON.parse(text) as Project[], () => []);
	const kernel = await startKernel({
		builtIn: fileURLToPath(new URL("../plugins", import.meta.url)),
		off: NOT_YET,
		home,
		own,
		projects: async () => projects,
		onProblem: ({ plugin, message }) => log(`plugin ${plugin ?? "host"}: ${message}`),
	});
	const kept = await kernel.host.get(Kept, {}, kernel.context);
	const parts = await kernel.host.registry(Parts, kernel.context);
	/** Moves with everything that can change how a part comes out. */
	let seq = 1;
	let heard = Promise.withResolvers<void>();
	const moved = () => {
		seq += 1;
		heard.resolve();
		heard = Promise.withResolvers<void>();
	};
	here.follow(moved);
	const rows = await kept.rows.watch(kernel.context);
	rows.start(async () => moved());

	let stopped = false;
	const watching = (async () => {
		while (!stopped) {
			await delay(1_000, undefined, { ref: false });
			if (!stopped) await kernel.apply().catch((error) => log(`plugins: ${error instanceof Error ? error.message : error}`));
		}
	})();

	return {
		/** What extensions change, from their latest load. */
		extensions(all: readonly { readonly id: string; readonly changes: readonly Change[] }[]) {
			here.tellExtensions(all.filter(({ changes }) => changes.length > 0).map(({ id, changes }) => ({ plugin: id, home: "", changes })));
		},
		methods: {
			plugins: () => ({
				seq,
				plugins: here.plugins().filter(({ folder }) => !folder.startsWith(fileURLToPath(new URL("../plugins/", import.meta.url)))),
				changers: here.extensions().map(({ plugin }) => plugin),
				switches: kept.rows.value.flatMap(({ name, place, value }) => (name.startsWith("switch/") ? [{ plugin: name.slice(7), place, on: value === "true" }] : [])),
				skipped: kept.skipped.value,
			}),
			/** Answers once something moved after `after`, or after a while. */
			pluginsWait: async ({ after = 0 }: { after?: number }) => {
				if (seq === after) await Promise.race([heard.promise, delay(WAIT_MS, undefined, { ref: false })]);
				return { seq };
			},
			pluginProjects: async ({ projects: now = [] }: { projects?: readonly Project[] }) => {
				if (JSON.stringify(now) === JSON.stringify(projects)) return {};
				projects = now;
				await writeFile(projectsFile, JSON.stringify(now));
				await kernel.apply();
				return {};
			},
			/** Each project's steps, from the ones its ledger has. One no plugin changes is left out. */
			ledgerSteps: ({ projects = [] }: { projects?: readonly { project: string; steps: readonly Step[] }[] }) => ({
				seq,
				steps: Object.fromEntries(
					projects.flatMap(({ project, steps }) => {
						const now = parts.value.at(LedgerSteps, steps, pathTo({ project }));
						return JSON.stringify(now) === JSON.stringify(steps) ? [] : [[project, now]];
					}),
				),
			}),
			pluginSwitch: async ({ plugin, place = "", on }: { plugin: string; place?: Place; on: boolean | null }) => {
				await kept.set({ name: switchName(plugin), place, value: on === null ? null : String(on) }, kernel.context);
				return {};
			},
			pluginAllow: async ({ plugin, home: at, on }: { plugin: string; home: Place; on: boolean }) => {
				if (!here.plugins().some(({ name, home: of }) => name === plugin && of === at)) throw Object.assign(new Error(`there is no plugin ${plugin} there`), { code: "not_found" });
				await kernel.allow(at, plugin, on);
				return {};
			},
		},
		close: async () => {
			stopped = true;
			await watching;
			await kernel.close();
		},
	};
}

/** For an extension's `ah`: a part by its name, or as a plugin has it. */
export const makeChange = (part: string | Part<unknown>, make: (now: unknown, path: readonly Place[]) => unknown): Change =>
	change(typeof part === "string" ? { name: part } : part, make);
