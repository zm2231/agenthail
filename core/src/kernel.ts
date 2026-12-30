// The kernel: a host, the plugin loader and nothing about any feature. Everything it runs comes from plugin folders.
import { createHost, type Host } from "@earendil-works/chord";
import { BACKGROUND_CONTEXT } from "@earendil-works/chord/context";
import { createPlugins } from "@earendil-works/chord/plugins";
import { openStore, sqliteBackend } from "@earendil-works/chord";
import { openNodeSqliteDatabase } from "@earendil-works/chord/sqlite/node";
import { join } from "node:path";
import * as api from "./api/index.ts";
import { EVERYWHERE, type Place } from "./api/places.ts";
import type { PluginInfo } from "./api/plugins.ts";
import { allowedKey, type Found, findPlugins, mount, type Project, readAllowed, writeAllowed } from "./folders.ts";
import { choosePlugins } from "./manifest.ts";

type Principal = { readonly kind: "server" };

export type Problem = { readonly plugin?: string; readonly message: string };

/** What went wrong, naming the object it happened in. */
function words(error: { readonly kind: string }): string {
	const { object, failure, error: cause } = error as { object?: string; failure?: { error?: unknown }; error?: unknown };
	const reason = cause ?? failure?.error;
	return [error.kind, object, reason instanceof Error ? reason.message : reason].filter((part) => part !== undefined).join(": ");
}

/** What the built-in plugins ask the kernel about the others. */
function makeHere() {
	let infos: ReadonlyMap<string, PluginInfo> = new Map();
	const followers = new Set<() => void>();
	return {
		/** Lets a project's plugin run, or stops it. */
		allow: async (_home: Place, _name: string, _on: boolean): Promise<unknown> => undefined,
		locate: (folder: string): { plugin: string; home: Place } => ({ plugin: infos.get(folder)?.name ?? folder, home: infos.get(folder)?.home ?? EVERYWHERE }),
		plugins: () => [...infos.values()],
		follow(heard: () => void) {
			followers.add(heard);
			return () => void followers.delete(heard);
		},
		tell(now: ReadonlyMap<string, PluginInfo>) {
			infos = now;
			for (const heard of followers) heard();
		},
	};
}
export type Here = ReturnType<typeof makeHere>;

export async function startKernel(options: {
	/** The built-in plugins. */
	readonly roots: readonly string[];
	/** Built-in plugins left out, by folder. */
	readonly off?: readonly string[];
	/** Holds the plugins' data, what the person allowed, and links to their plugins. */
	readonly home: string;
	/** The person's own plugins. */
	readonly own?: string;
	readonly projects?: () => Promise<readonly Project[]>;
	readonly onProblem: (problem: Problem) => void;
}) {
	const context = BACKGROUND_CONTEXT;
	const here = makeHere();
	const modules = { "@agenthail/api": api, "@agenthail/kernel": { here } };
	const off = new Set(options.off);
	const mounted = join(options.home, "mounted");
	const allowedFile = join(options.home, "allowed.json");
	let found: readonly Found[] = [];
	let infos = new Map<string, PluginInfo>();
	const told = new Map<string, string>();
	const tell = (failed: ReadonlyMap<string, string> = new Map()) => {
		for (const [folder, why] of failed) if (infos.has(folder)) infos.set(folder, { ...infos.get(folder)!, problem: why });
		for (const [folder, { problem, name }] of infos) {
			if (problem && told.get(folder) !== problem) options.onProblem({ plugin: name, message: problem });
			problem ? told.set(folder, problem) : told.delete(folder);
		}
		here.tell(infos);
	};
	const look = async () => {
		found = await findPlugins(options.own, (await options.projects?.()) ?? []);
		return mount(mounted, found);
	};
	await look();
	const plugins = createPlugins(
		{
			roots: [...options.roots, mounted],
			kinds: { server: { platform: "node", hostPackages: Object.keys(modules) } },
			select: async ({ plugins: all }) => {
				const allowed = await readAllowed(allowedFile);
				const chosen = await choosePlugins(all, {
					off,
					homeOf: (folder) => found.find(({ link }) => link === folder)?.home ?? EVERYWHERE,
					allowed: (home, name) => allowed.has(allowedKey(home, name)),
				});
				infos = chosen.infos;
				here.tell(infos);
				return chosen.choices;
			},
			onError: (error) => options.onProblem({ message: words(error) }),
		},
		context,
	);
	const store = await openStore(sqliteBackend(await openNodeSqliteDatabase(join(options.home, "core.sqlite"))), context);
	const host: Host<Principal> = createHost<Principal>({
		principal: { kind: "server" },
		store,
		onError: (error) => options.onProblem({ message: words(error) }),
	});
	const loaded = await plugins.load(host, { kind: "server", core: [], modules }, context);
	tell(new Map(loaded.failed.map(({ plugin, error }) => [plugin, String(error)])));

	/** Builds what changed and swaps it in. A plugin that fails keeps running its old code. */
	const apply = async () => {
		await look();
		const applied = await plugins.apply([plugins.step("server", host as Host)], context);
		tell();
		return applied;
	};
	/** Lets a project's plugin run, or stops it. */
	const allow = async (home: Place, name: string, on: boolean) => {
		const allowed = await readAllowed(allowedFile);
		on ? allowed.add(allowedKey(home, name)) : allowed.delete(allowedKey(home, name));
		await writeAllowed(allowedFile, allowed);
		return apply();
	};
	here.allow = allow;
	return {
		host,
		context,
		/** Plugins whose files changed since they were loaded. */
		changed: () => plugins.state.value.dirty,
		look,
		apply,
		allow,
		close: async () => {
			await host.close(context);
			await store.close(context);
			plugins.close();
		},
	};
}
