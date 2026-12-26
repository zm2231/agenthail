// plugin.json, as in Pi Roam: a plugin's name, title, description and the plugins it needs.
import { readFile } from "node:fs/promises";
import { join } from "node:path";
import type { Plugin, PluginChoice } from "@earendil-works/chord/plugins";
import type { Problem } from "./kernel.ts";

type Manifest = { readonly name: string; readonly title: string; readonly requires: readonly string[] };

async function readManifest(dir: string): Promise<Manifest> {
	const { name, title, requires = [] } = JSON.parse(await readFile(join(dir, "plugin.json"), "utf8"));
	if (typeof name !== "string" || typeof title !== "string") throw new Error("it needs a name and a title");
	if (!Array.isArray(requires) || requires.some((one) => typeof one !== "string")) throw new Error("requires is a list of plugin names");
	return { name, title, requires };
}

export async function chooseByManifest(found: readonly Plugin[], off: ReadonlySet<string>, onProblem: (problem: Problem) => void): Promise<Map<string, PluginChoice>> {
	const choices = new Map<string, PluginChoice>();
	const running = new Map<string, { readonly folder: string; readonly requires: readonly string[] }>();
	const leave = (folder: string, reason: string, tell = true) => {
		choices.set(folder, { kind: "exclude", reason });
		if (tell) onProblem({ plugin: folder, message: reason });
	};
	for (const { name: folder, dir } of found) {
		if (off.has(folder)) {
			leave(folder, "off", false);
			continue;
		}
		try {
			const { name, requires } = await readManifest(dir);
			const other = running.get(name);
			if (other) leave(folder, `${name} is already the plugin in ${other.folder}`);
			else running.set(name, { folder, requires });
		} catch (error) {
			leave(folder, `plugin.json can't be used: ${error instanceof Error ? error.message : error}`);
		}
	}
	// Leaving one out can leave out those that need it.
	for (let again = true; again; ) {
		again = false;
		for (const [name, { folder, requires }] of running) {
			const missing = requires.find((one) => !running.has(one));
			if (missing === undefined) continue;
			running.delete(name);
			leave(folder, `it needs ${missing}, which isn't running`);
			again = true;
		}
	}
	for (const { folder } of running.values()) choices.set(folder, { kind: "load", required: false });
	return choices;
}
