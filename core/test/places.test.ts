// A built-in feature changed everywhere and in one project, by folders alone.
import { afterEach, expect, test } from "bun:test";
import { mkdir, mkdtemp, realpath, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { Kept, type Part, Parts, pathTo, Plugins, projectPlace, switchName } from "../src/api/index.ts";
import { startKernel } from "../src/kernel.ts";

const cleanups: (() => Promise<unknown>)[] = [];
afterEach(async () => {
	for (const cleanup of cleanups.splice(0).reverse()) await cleanup();
});

/** Stands in for a built-in feature's part. */
const Steps: Part<readonly string[]> = { name: "agenthail.ledger.steps", check: (steps) => (steps.length > 0 ? null : "there has to be a step") };
const BASE = ["Build", "Review", "Ship"];

async function start() {
	const home = await realpath(await mkdtemp(join(tmpdir(), "agenthail-places-")));
	cleanups.push(() => rm(home, { recursive: true, force: true }));
	const projects = ["one", "two"].map((id) => ({ id, root: join(home, id) }));
	const put = async (dir: string, name: string, make: string) => {
		await mkdir(join(home, dir, name), { recursive: true });
		await writeFile(join(home, dir, name, "plugin.json"), JSON.stringify({ name: `acme.${name}`, title: name }));
		await writeFile(
			join(home, dir, name, "server.ts"),
			`import { plugin, str } from "@agenthail/api";
const acme = plugin("acme.${name}");
const Steps = plugin("agenthail.ledger").part<readonly string[]>("steps");
export default acme.server((ah) => ah.change(Steps, ${make}));`,
		);
	};
	const boot = async () => {
		const kernel = await startKernel({
			roots: [fileURLToPath(new URL("../plugins", import.meta.url))],
			off: ["agenthail-today", "requests", "sessions", "needs-you", "door"],
			home, own: join(home, "own"), projects: async () => projects, onProblem: () => {},
		});
		let open = true;
		const close = async () => void (open && ((open = false), await kernel.close()));
		cleanups.push(close);
		const steps = async (project?: string) => {
			const parts = await kernel.host.registry(Parts, kernel.context);
			return parts.value.at(Steps, BASE, pathTo({ project: project ?? null })).join(" ");
		};
		return { kernel, close, steps, kept: await kernel.host.get(Kept, {}, kernel.context), plugins: await kernel.host.get(Plugins, {}, kernel.context) };
	};
	return { put, boot };
}

const QA = `(steps) => steps.toSpliced(2, 0, "QA")`;

test("a project's plugin changes a built-in part there alone, once it's allowed", async () => {
	const { put, boot } = await start();
	await put("own", "sign-off", `(steps) => [...steps, "Sign off"]`);
	await put("one/.agenthail/plugins", "qa", QA);
	await put("two/.agenthail/plugins", "qa", `() => ["Just do it"]`);
	const { kernel, steps, plugins, kept, close } = await boot();
	expect(await steps("one")).toBe("Build Review Ship Sign off");
	expect(plugins.all.value.filter(({ allowed }) => !allowed).map(({ name, home }) => [name, home]).sort()).toEqual([["acme.qa", "project:one"], ["acme.qa", "project:two"]]);

	await kernel.allow(projectPlace("one"), "acme.qa", true);
	expect([await steps(), await steps("one"), await steps("two")]).toEqual(["Build Review Ship Sign off", "Build Review QA Ship Sign off", "Build Review Ship Sign off"]);
	await kernel.allow(projectPlace("two"), "acme.qa", true);
	expect(await steps("two")).toBe("Just do it");

	await kept.set({ name: switchName("acme.sign-off"), place: projectPlace("one"), value: "false" }, kernel.context);
	expect([await steps(), await steps("one")]).toEqual(["Build Review Ship Sign off", "Build Review QA Ship"]);
	await close();
	expect(await (await boot()).steps("one")).toBe("Build Review QA Ship");
});

test("a change that breaks is left out and told of, and mending it brings it back", async () => {
	const { put, boot } = await start();
	await put("own", "sign-off", `(steps) => [...steps, "Sign off"]`);
	await put("one/.agenthail/plugins", "qa", `() => []`);
	const { kernel, steps, kept } = await boot();
	await kernel.allow(projectPlace("one"), "acme.qa", true);
	expect(await steps("one")).toBe("Build Review Ship Sign off");
	while (kept.skipped.value.length === 0) await Bun.sleep(2);
	expect(kept.skipped.value).toEqual([{ plugin: "acme.qa", part: Steps.name, why: "there has to be a step" }]);

	await put("one/.agenthail/plugins", "qa", `(steps) => { (steps as string[]).pop(); return steps; }`);
	while (kernel.changed().length === 0) await Bun.sleep(5);
	await kernel.apply();
	expect(await steps("one")).toBe("Build Review Ship Sign off");
	await put("one/.agenthail/plugins", "qa", QA);
	while (kernel.changed().length === 0) await Bun.sleep(5);
	await kernel.apply();
	expect(await steps("one")).toBe("Build Review QA Ship Sign off");
});
