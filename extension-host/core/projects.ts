// The projects on this computer, by the ids their ledgers go by.
import { execFile } from "node:child_process";
import { readFile, writeFile } from "node:fs/promises";
import { promisify } from "node:util";
import type { Project } from "./folders.ts";

type Listed = { readonly id: string; readonly archived?: boolean; readonly checkouts?: readonly { readonly rootPath?: string; readonly host?: { readonly state?: string }; readonly added?: boolean }[] | null };

/** Read from the running service. When it doesn't answer, the last list stands: a restart is no reason to stop a plugin. */
export async function readProjects(kept: string): Promise<Project[]> {
	try {
		const { stdout } = await promisify(execFile)(process.env.AGENTHAIL_BIN ?? "agenthail", ["project", "list", "--json"], { timeout: 20_000, maxBuffer: 64 * 1024 * 1024 });
		const projects = (JSON.parse(stdout) as { projects: Listed[] }).projects.flatMap((one) => {
			const here = one.archived ? [] : (one.checkouts ?? []).filter((at) => at.rootPath && (at.host?.state ?? "local") === "local");
			const root = (here.find(({ added }) => added) ?? here[0])?.rootPath;
			return root ? [{ id: one.id, root }] : [];
		});
		await writeFile(kept, JSON.stringify(projects));
		return projects;
	} catch {
		return JSON.parse(await readFile(kept, "utf8").catch(() => "[]")) as Project[];
	}
}
