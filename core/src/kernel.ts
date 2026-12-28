// The kernel: a host, the plugin loader and nothing about any feature. Everything it runs comes from plugin folders.
import { createHost, type Host } from "@earendil-works/chord";
import { BACKGROUND_CONTEXT } from "@earendil-works/chord/context";
import { createPlugins } from "@earendil-works/chord/plugins";
import { openStore, sqliteBackend } from "@earendil-works/chord";
import { openNodeSqliteDatabase } from "@earendil-works/chord/sqlite/node";
import * as api from "./api/index.ts";
import { chooseByManifest } from "./manifest.ts";

type Principal = { readonly kind: "server" };

export type Problem = { readonly plugin?: string; readonly message: string };

/** What went wrong, naming the object it happened in. */
function words(error: { readonly kind: string }): string {
	const { object, failure, error: cause } = error as { object?: string; failure?: { error?: unknown }; error?: unknown };
	const reason = cause ?? failure?.error;
	return [error.kind, object, reason instanceof Error ? reason.message : reason].filter((part) => part !== undefined).join(": ");
}

export async function startKernel(options: {
	readonly roots: readonly string[];
	/** Plugins left out, by name. */
	readonly off?: readonly string[];
	/** The file plugins keep their data in. */
	readonly data: string;
	readonly onProblem: (problem: Problem) => void;
}) {
	const context = BACKGROUND_CONTEXT;
	const modules = { "@agenthail/api": api };
	const off = new Set(options.off);
	const plugins = createPlugins(
		{
			roots: [...options.roots],
			kinds: { server: { platform: "node", hostPackages: Object.keys(modules) } },
			select: ({ plugins: found }) => chooseByManifest(found, off, options.onProblem),
			onError: (error) => options.onProblem({ message: words(error) }),
		},
		context,
	);
	const store = await openStore(sqliteBackend(await openNodeSqliteDatabase(options.data)), context);
	const host: Host<Principal> = createHost<Principal>({
		principal: { kind: "server" },
		store,
		onError: (error) => options.onProblem({ message: words(error) }),
	});
	const loaded = await plugins.load(host, { kind: "server", core: [], modules }, context);
	for (const { plugin, error } of loaded.failed) options.onProblem({ plugin, message: String(error) });
	return {
		host,
		context,
		/** Plugins whose files changed since they were loaded. */
		changed: () => plugins.state.value.dirty,
		/** Builds what changed and swaps it in. A plugin that fails keeps running its old code. */
		apply: async () => {
			const built = await plugins.build(plugins.state.value.dirty, context);
			return plugins.rollout([plugins.step("server", host as Host)], built, context);
		},
		close: async () => {
			await host.close(context);
			await store.close(context);
			plugins.close();
		},
	};
}
