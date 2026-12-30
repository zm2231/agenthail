// Puts every plugin's changes together, and keeps settings and switches.
import { arr, type Ctx, defineFacet, isOn, Kept, obj, PartChanges, Parts, plugin, type PluginInfo, Plugins, resolve, Routes, Row, type Skipped, sleep, switchName } from "@agenthail/api";
import { here } from "@agenthail/kernel";

const Stored = plugin("agenthail.parts").document("kept", {
	version: 1,
	schema: obj({ rows: arr(Row) }),
	initial: () => ({ rows: [] }),
	persist: true,
	checkpointWhen: (_value, _ops, { deltasSinceBase }) => deltasSinceBase >= 50,
});

export default defineFacet((host) => {
	host.serve(PartChanges, { compose: (table) => table.map(({ plugin: folder, value }) => ({ ...here.locate(folder), changes: value })) });
	host.serve(Plugins, (_params, self) => {
		const all = self.writable<readonly PluginInfo[]>(here.plugins());
		self.open(
			async () => here.follow(() => all.set(here.plugins())),
			async (stop) => stop(),
		);
		return { all: self.derive([all], ([value]) => [...value]) };
	});
	host.serve(Kept, (_params, self) => {
		const stored = self.document(Stored);
		const changers = self.registry(PartChanges);
		const skipped = self.writable<readonly Skipped[]>([]);
		self.contribute(Parts, {
			at: (part, base, path) =>
				resolve(part, base, path, [...changers.value, ...here.extensions()], ({ plugin: name }, along) => isOn(stored.value.rows, name, along), (one) => {
					if (skipped.value.some((had) => had.plugin === one.plugin && had.part === one.part && had.why === one.why)) return;
					const rest = skipped.value.filter((had) => had.plugin !== one.plugin || had.part !== one.part);
					// A part may be read while something is being worked out, when nothing can be set.
					queueMicrotask(() => skipped.set([...rest, one]));
				}),
		});
		const { promise: live, resolve: started } = Promise.withResolvers<Ctx>();
		self.onLive(async (ctx) => {
			started(ctx);
			for (;;) await sleep(3_600_000, ctx);
		});
		const set = async (name: string, place: string, value: string | null, ctx: Ctx) => {
			await self.tx(async (tx) => {
				const draft = await tx.draft(stored);
				draft.rows = [...draft.rows.filter((row) => row.name !== name || row.place !== place), ...(value === null ? [] : [{ name, place, value }])];
			}, ctx);
			return null;
		};
		const post = (at: string, act: (body: Record<string, unknown>) => Promise<unknown>) => ({
			at,
			handle: async (request: Request) => {
				await act((await request.json().catch(() => ({}))) as Record<string, unknown>);
				return Response.json({ ok: true });
			},
		});
		self.contribute(Routes, [
			{ at: "GET /plugins", handle: async () => Response.json({ plugins: here.plugins(), switches: stored.value.rows.filter(({ name }) => name.startsWith("switch/")), skipped: skipped.value }) },
			// Turns a plugin off or on somewhere, or with null leaves that to what applies further out.
			post("POST /plugins/switch", async ({ name, place, on }) => set(switchName(String(name)), String(place ?? ""), on === null ? null : String(on === true), await live)),
			post("POST /plugins/allow", async ({ name, home, on }) => here.allow(String(home), String(name), on === true)),
		]);
		return {
			rows: self.derive([stored], ([value]) => value.rows),
			skipped: self.derive([skipped], ([value]) => [...value]),
			set: async ({ name, place, value }, ctx) => set(name, place, value, ctx),
		};
	});
	host.serve(Parts, { compose: (table) => table[0]?.value ?? { at: (_part, base) => base } });
});
