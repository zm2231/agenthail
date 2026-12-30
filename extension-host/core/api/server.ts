// What a plugin's `server.ts` is given: `export default server((ah) => { ... })`.
import { type Ctx, defineFacet } from "@earendil-works/chord";
import { Kept, type Setting, switchName, valueAt } from "./kept.ts";
import { type Change, change, type Part, PartChanges } from "./parts.ts";
import { Parts } from "./plugins.ts";
import type { Path, Place } from "./places.ts";
import { type Route, Routes } from "./routes.ts";
import { local, sleep } from "@earendil-works/chord";

export type Running = {
	/** Stops when the plugin is turned off, changed or the core stops. */
	readonly signal: AbortSignal;
	/** A part as it is along `path`, with every change that applies there. */
	part<T>(part: Part<T>, base: T, path: Path): T;
	setting<T>(setting: Setting<T>, path: Path): T;
	set<T>(setting: Setting<T>, place: Place, value: T | null): Promise<void>;
	turn(plugin: string, place: Place, on: boolean | null): Promise<void>;
};

export type Ah = {
	change<T>(part: Part<T>, make: (now: T, path: Path) => T): void;
	route(at: string, handle: (request: Request, ah: Running, signal: AbortSignal) => Promise<Response>): void;
	/** Runs once the plugin is up, and again `everySeconds` after each run ends. One that fails is told of and tried again. */
	job(name: string, everySeconds: number, run: (ah: Running) => Promise<void>): void;
};

export function server(name: string, setup: (ah: Ah) => void) {
	const changes: Change[] = [];
	const routes: { at: string; handle: Parameters<Ah["route"]>[1] }[] = [];
	const jobs: { name: string; every: number; run: (ah: Running) => Promise<void> }[] = [];
	setup({
		change: (part, make) => void changes.push(change(part, make)),
		route: (at, handle) => void routes.push({ at, handle }),
		job: (job, every, run) => void jobs.push({ name: job, every, run }),
	});
	const Run = local(`${name}.server`, { version: 1, params: {}, members: {} });
	return defineFacet((host, facet) => {
		if (changes.length > 0) facet.contribute(PartChanges, changes);
		if (routes.length + jobs.length === 0) return;
		host.serve(Run, (_params, self) => {
			const kept = self.get(Kept, {});
			const parts = self.registry(Parts);
			const { promise: live, resolve: started } = Promise.withResolvers<Ctx>();
			const running = (ctx: Ctx): Running => ({
				signal: ctx.abortSignal ?? new AbortController().signal,
				part: (part, base, path) => parts.value.at(part, base, path),
				setting: (one, path) => valueAt(kept.rows.value, one, path),
				set: async (one, place, value) => void (await kept.set({ name: one.name, place, value: value === null ? null : JSON.stringify(value) }, ctx)),
				turn: async (plugin, place, on) => void (await kept.set({ name: switchName(plugin), place, value: on === null ? null : String(on) }, ctx)),
			});
			if (routes.length > 0)
				self.contribute(Routes, routes.map(({ at, handle }): Route => ({ at, handle: async (request, signal) => handle(request, running(await live), signal) })));
			self.onLive(async (ctx) => {
				started(ctx);
				await Promise.all(
					jobs.map(async ({ name: job, every, run }) => {
						for (;;) {
							await run(running(ctx)).catch((error) => {
								if (!ctx.abortSignal?.aborted) console.error(`${name}: ${job}: ${error instanceof Error ? error.message : error}`);
							});
							await sleep(every * 1_000, ctx);
						}
					}),
				);
			});
			return {};
		});
	});
}
