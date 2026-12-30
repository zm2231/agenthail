// The kernel: a host, the plugin loader and nothing about any feature. Everything it runs comes from plugin folders.
import { join } from "node:path";
import { setTimeout as delay } from "node:timers/promises";
import { pathToFileURL } from "node:url";
import { createHost, type Facet, openStore, type PluginFacet, sqliteBackend } from "@earendil-works/chord";
import { BACKGROUND_CONTEXT } from "@earendil-works/chord/context";
import { openNodeSqliteDatabase } from "@earendil-works/chord/sqlite/node";
import type { Place } from "./api/places.ts";
import type { PluginInfo } from "./api/plugins.ts";
import { allowedKey, type Found, findPlugins, type Project, readAllowed, writeAllowed } from "./folders.ts";
import { here } from "./here.ts";
import { choosePlugins } from "./manifest.ts";

type Principal = { readonly kind: "server" };
export type Problem = { readonly plugin?: string; readonly message: string };

/** What went wrong, naming the object it happened in. */
function words(error: { readonly kind: string }): string {
	const { object, failure, error: cause } = error as { object?: string; failure?: { error?: unknown }; error?: unknown };
	const reason = cause ?? failure?.error;
	return [error.kind, object, reason instanceof Error ? reason.message : reason].filter((part) => part !== undefined).join(": ");
}

const LOAD_MS = 10_000;
let generation = 0;
/** The plugin's code as its files are now, whatever was loaded of it before. */
async function evaluate({ dir }: Found): Promise<Facet<Principal>> {
	const url = pathToFileURL(join(dir, "server.ts"));
	generation += 1;
	url.searchParams.set("agenthail-load", `p${generation}`);
	url.searchParams.set("agenthail-root", `${pathToFileURL(dir).pathname}/`);
	const slow = delay(LOAD_MS, undefined, { ref: false }).then(() => {
		throw new Error(`it didn't finish loading in ${LOAD_MS / 1_000} seconds`);
	});
	const { default: facet } = (await Promise.race([import(url.href), slow])) as { default?: Facet<Principal> };
	if (!facet) throw new Error("server.ts has no default export");
	return facet;
}

export async function startKernel(options: {
	/** The folder of the built-in plugins. */
	readonly builtIn: string;
	/** Built-in plugins left out, by folder. */
	readonly off?: readonly string[];
	/** Holds the plugins' data and what the person allowed. */
	readonly home: string;
	/** The person's own plugins. */
	readonly own?: string;
	readonly projects?: () => Promise<readonly Project[]>;
	readonly onProblem: (problem: Problem) => void;
}) {
	const context = BACKGROUND_CONTEXT;
	const off = new Set(options.off);
	const allowedFile = join(options.home, "allowed.json");
	/** What runs of each plugin, and the version of its files that was last tried. */
	const running = new Map<string, { print: string; facet: Facet<Principal> | null; problem: string | null }>();
	const told = new Map<string, string>();
	let last = "";

	const store = await openStore(sqliteBackend(await openNodeSqliteDatabase(join(options.home, "core.sqlite"))), context);
	const host = createHost<Principal>({ principal: { kind: "server" }, store, onError: (error) => options.onProblem({ message: words(error) }) });

	const tell = (infos: ReadonlyMap<string, PluginInfo>) => {
		for (const [folder, { problem, name }] of infos) {
			if (problem && told.get(folder) !== problem) options.onProblem({ plugin: name, message: problem });
			problem ? told.set(folder, problem) : told.delete(folder);
		}
		here.tell(infos);
	};

	let started = false;
	const look = async (): Promise<boolean> => {
		const found = await findPlugins(options.builtIn, options.own, (await options.projects?.()) ?? []);
		const allowed = await readAllowed(allowedFile);
		const print = JSON.stringify([found.map(({ folder, print }) => [folder, print]), [...allowed]]);
		if (print === last) return false;
		const infos = await choosePlugins(found, { off, allowed: (home, name, dir) => allowed.has(allowedKey(home, name, dir)) });
		for (const folder of running.keys()) if (!infos.get(folder)?.running) running.delete(folder);
		for (const one of found) {
			if (!infos.get(one.folder)?.running) continue;
			const had = running.get(one.folder);
			if (had?.print === one.print) continue;
			try {
				running.set(one.folder, { print: one.print, facet: await evaluate(one), problem: null });
			} catch (error) {
				// Its old code goes on.
				running.set(one.folder, { print: one.print, facet: had?.facet ?? null, problem: error instanceof Error ? error.message : String(error) });
			}
		}
		// Before the change, so what plugins contribute is known to be theirs as it arrives.
		here.tell(infos);
		const facets = [...running].flatMap(([plugin, { facet }]): PluginFacet<Principal>[] => (facet ? [{ name: plugin, facet }] : []));
		const { failed } = started ? await host.reload(facets, context) : await host.load(facets, context);
		started = true;
		const why = new Map(failed.map(({ plugin, error }) => [plugin, error instanceof Error ? error.message : String(error)]));
		for (const [folder, { facet, problem }] of running) {
			const wrong = problem ?? why.get(folder) ?? null;
			const info = infos.get(folder);
			if (wrong && info) infos.set(folder, { ...info, problem: wrong, running: facet !== null });
		}
		last = print;
		tell(infos);
		return true;
	};
	/** Takes up whatever changed: files, projects, what's allowed. One look at a time. */
	let line: Promise<unknown> = Promise.resolve();
	const apply = (): Promise<boolean> => {
		const mine = line.then(look);
		line = mine.catch(() => undefined);
		return mine;
	};
	const allow = async (home: Place, name: string, on: boolean) => {
		const named = here.plugins().filter((one) => one.name === name && one.home === home);
		if (named.length === 0) throw Object.assign(new Error(`there is no plugin ${name} there`), { code: "not_found" });
		if (on && named.length > 1) throw Object.assign(new Error(`${named.length} plugins there are called ${name}; rename one first`), { code: "invalid" });
		const allowed = await readAllowed(allowedFile);
		for (const { folder } of named) on ? allowed.add(allowedKey(home, name, folder)) : allowed.delete(allowedKey(home, name, folder));
		await writeAllowed(allowedFile, allowed);
		return apply();
	};
	here.allow = allow;
	await apply();
	return {
		host,
		context,
		apply,
		allow,
		close: async () => {
			await line;
			await host.close(context);
			await store.close(context);
		},
	};
}
export type Kernel = Awaited<ReturnType<typeof startKernel>>;
