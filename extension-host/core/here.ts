// What the built-in plugins ask of the kernel running them.
import type { Changer } from "./api/parts.ts";
import { EVERYWHERE, type Place } from "./api/places.ts";
import type { PluginInfo } from "./api/plugins.ts";

function makeHere() {
	let infos: ReadonlyMap<string, PluginInfo> = new Map();
	let extensions: readonly Changer[] = [];
	const followers = new Set<() => void>();
	const heard = () => {
		for (const follow of followers) follow();
	};
	return {
		/** Lets a project's plugin run, or stops it. */
		allow: async (_home: Place, _name: string, _on: boolean): Promise<unknown> => undefined,
		locate: (folder: string): { plugin: string; home: Place } => ({ plugin: infos.get(folder)?.name ?? folder, home: infos.get(folder)?.home ?? EVERYWHERE }),
		plugins: () => [...infos.values()],
		/** What extensions change: they load on their own, beside the plugins. */
		extensions: () => extensions,
		follow(follow: () => void) {
			followers.add(follow);
			return () => void followers.delete(follow);
		},
		tell(now: ReadonlyMap<string, PluginInfo>) {
			infos = now;
			heard();
		},
		tellExtensions(now: readonly Changer[]) {
			extensions = now;
			heard();
		},
	};
}
export const here = makeHere();
