// plugin.json, as in Pi Roam: a plugin's name, title, description and the plugins it needs.
import { readFile } from "node:fs/promises";
import { basename, join } from "node:path";
import type { Plugin, PluginChoice } from "@earendil-works/chord/plugins";
import type { PluginInfo } from "./api/plugins.ts";
import { EVERYWHERE, type Place } from "./api/places.ts";

const NAME = /^[a-z][a-z0-9-]*(\.[a-z][a-z0-9-]*)+$/;

async function readManifest(dir: string) {
	const { name, title, description = "", requires = [] } = JSON.parse(await readFile(join(dir, "plugin.json"), "utf8"));
	if (typeof name !== "string" || typeof title !== "string") throw new Error("it needs a name and a title");
	if (!NAME.test(name)) throw new Error(`"${name}" is no plugin name: write it like acme.polls`);
	if (!Array.isArray(requires) || requires.some((one) => typeof one !== "string")) throw new Error("requires is a list of plugin names");
	return { name, title, description: String(description), requires: requires as string[] };
}

export type Chosen = { readonly choices: Map<string, PluginChoice>; readonly infos: Map<string, PluginInfo> };

export async function choosePlugins(
	found: readonly Plugin[],
	{ off, homeOf, allowed }: { readonly off: ReadonlySet<string>; readonly homeOf: (folder: string) => Place; readonly allowed: (home: Place, name: string) => boolean },
): Promise<Chosen> {
	const choices = new Map<string, PluginChoice>();
	const infos = new Map<string, PluginInfo>();
	const running = new Map<string, { readonly folder: string; readonly home: Place; readonly name: string; readonly requires: readonly string[] }>();
	const leave = (folder: string, why: string, change: Partial<PluginInfo> = {}) => {
		choices.set(folder, { kind: "exclude", reason: why });
		const info = infos.get(folder);
		if (info) infos.set(folder, { ...info, running: false, problem: why, ...change });
	};
	for (const { name: folder, dir } of found) {
		const home = homeOf(folder);
		infos.set(folder, { name: basename(dir), title: basename(dir), description: "", home, folder: dir, allowed: true, running: true, problem: null });
		if (off.has(folder)) {
			leave(folder, "off", { problem: null });
			continue;
		}
		try {
			const { requires, ...manifest } = await readManifest(dir);
			infos.set(folder, { ...infos.get(folder)!, ...manifest });
			const key = `${home} ${manifest.name}`;
			const everywhere = home === EVERYWHERE ? undefined : running.get(`${EVERYWHERE} ${manifest.name}`);
			if (running.has(key) || everywhere) leave(folder, `${manifest.name} is already the plugin in ${infos.get((running.get(key) ?? everywhere)!.folder)!.folder}`);
			// Its code isn't so much as looked at before that.
			else if (home !== EVERYWHERE && !allowed(home, manifest.name)) leave(folder, "waiting for you to allow it", { allowed: false, problem: null });
			else running.set(key, { folder, home, name: manifest.name, requires });
		} catch (error) {
			leave(folder, `plugin.json can't be used: ${error instanceof Error ? error.message : error}`);
		}
	}
	// Leaving one out can leave out those that need it.
	for (let again = true; again; ) {
		again = false;
		for (const [key, { folder, home, requires }] of running) {
			const missing = requires.find((one) => !running.has(`${EVERYWHERE} ${one}`) && !running.has(`${home} ${one}`));
			if (missing === undefined) continue;
			running.delete(key);
			leave(folder, `it needs ${missing}, which isn't running`);
			again = true;
		}
	}
	for (const { folder } of running.values()) choices.set(folder, { kind: "load", required: false });
	return { choices, infos };
}
