// Where plugins come from: the built-in ones, the person's own folder, and one in each project.
import { createHash } from "node:crypto";
import { readdir, readFile, realpath, rename, stat, writeFile } from "node:fs/promises";
import { join } from "node:path";
import { EVERYWHERE, type Place, projectPlace } from "./api/places.ts";

export type Project = { readonly id: string; readonly root: string };
/** `folder` is a name of its own, so two projects may have plugins of the same name. */
export type Found = { readonly folder: string; readonly dir: string; readonly home: Place; readonly print: string };

const short = (text: string) => createHash("sha256").update(text).digest("hex").slice(0, 10);

/** Tells one version of a plugin's files from another. */
async function printOf(dir: string): Promise<string> {
	const hash = createHash("sha256");
	const walk = async (at: string): Promise<void> => {
		for (const entry of (await readdir(at, { withFileTypes: true })).sort((a, b) => a.name.localeCompare(b.name))) {
			if (entry.name === "node_modules" || entry.name.startsWith(".")) continue;
			const path = join(at, entry.name);
			if (entry.isDirectory()) await walk(path);
			else if (/\.(ts|mts|js|mjs|json)$/.test(entry.name)) {
				const { mtimeMs, size } = await stat(path);
				hash.update(`${path} ${mtimeMs} ${size}\n`);
			}
		}
	};
	await walk(dir);
	return hash.digest("hex");
}

async function pluginsIn(dir: string): Promise<string[]> {
	const entries = await readdir(dir, { withFileTypes: true }).catch(() => []);
	const found: string[] = [];
	for (const entry of entries) {
		if (!/^[a-z0-9][a-z0-9-]*$/.test(entry.name)) continue;
		const files: string[] = await readdir(join(dir, entry.name)).catch(() => []);
		// One with only a screen is the app's to run.
		if (files.includes("server.ts")) found.push(entry.name);
	}
	return found;
}

export async function findPlugins(builtIn: string, own: string | undefined, projects: readonly Project[]): Promise<Found[]> {
	const found: Found[] = [];
	const look = async (dir: string, home: Place, prefix: string) => {
		for (const name of await pluginsIn(dir)) {
			// One being written or taken away right now is found by the next look.
			const real = await realpath(join(dir, name)).catch(() => null);
			const print = real && (await printOf(real).catch(() => null));
			if (real && print) found.push({ folder: `${prefix}${name}`, dir: real, home, print });
		}
	};
	await look(builtIn, EVERYWHERE, "");
	if (own) await look(own, EVERYWHERE, "own-");
	for (const { id, root } of projects) await look(join(root, ".agenthail", "plugins"), projectPlace(id), `p${short(id)}-`);
	return found;
}

/** The projects' plugins the person allowed to run, by place, name and folder. */
export async function readAllowed(file: string): Promise<Set<string>> {
	const text = await readFile(file, "utf8").catch(() => "[]");
	return new Set(JSON.parse(text) as string[]);
}
export async function writeAllowed(file: string, allowed: ReadonlySet<string>): Promise<void> {
	await writeFile(`${file}.new`, JSON.stringify([...allowed].sort(), null, "\t"), { mode: 0o600 });
	await rename(`${file}.new`, file);
}
/** A copy of the same project in another folder is other code, so it's asked about again. */
export const allowedKey = (home: Place, name: string, dir: string) => JSON.stringify([home, name, dir]);
