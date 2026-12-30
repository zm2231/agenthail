// Where plugins come from besides the built-in ones: the person's own folder, and one in each project. Each is linked into
// one place the loader reads, under a name of its own, so two projects may have plugins of the same name.
import { createHash } from "node:crypto";
import { mkdir, readdir, readFile, readlink, realpath, rename, rm, symlink, writeFile } from "node:fs/promises";
import { join } from "node:path";
import { EVERYWHERE, type Place, projectPlace } from "./api/places.ts";

export type Project = { readonly id: string; readonly root: string };
export type Found = { readonly link: string; readonly dir: string; readonly home: Place };

const short = (text: string) => createHash("sha256").update(text).digest("hex").slice(0, 10);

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

export async function findPlugins(own: string | undefined, projects: readonly Project[]): Promise<Found[]> {
	const found: Found[] = [];
	const look = async (dir: string, home: Place, prefix: string) => {
		for (const name of await pluginsIn(dir)) found.push({ link: `${prefix}-${name}`, dir: await realpath(join(dir, name)), home });
	};
	if (own) await look(own, EVERYWHERE, "own");
	for (const { id, root } of projects) await look(join(root, ".agenthail", "plugins"), projectPlace(id), `p${short(id)}`);
	return found;
}

/** Makes `dir` hold a link to each and nothing else. Says whether that changed anything. */
export async function mount(dir: string, found: readonly Found[]): Promise<boolean> {
	await mkdir(dir, { recursive: true });
	const want = new Map(found.map(({ link, dir: to }) => [link, to]));
	let changed = false;
	for (const name of await readdir(dir)) {
		if (want.get(name) === (await readlink(join(dir, name)).catch(() => null))) want.delete(name);
		else {
			await rm(join(dir, name), { recursive: true, force: true });
			changed = true;
		}
	}
	for (const [name, to] of want) {
		await symlink(to, join(dir, name));
		changed = true;
	}
	return changed;
}

/** The projects' plugins the person allowed to run, by place and name. */
export async function readAllowed(file: string): Promise<Set<string>> {
	const text = await readFile(file, "utf8").catch(() => "[]");
	return new Set(JSON.parse(text) as string[]);
}
export async function writeAllowed(file: string, allowed: ReadonlySet<string>): Promise<void> {
	await writeFile(`${file}.new`, JSON.stringify([...allowed].sort(), null, "\t"), { mode: 0o600 });
	await rename(`${file}.new`, file);
}
export const allowedKey = (home: Place, name: string) => `${home} ${name}`;
