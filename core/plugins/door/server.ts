// One HTTP server for every plugin's routes, on this computer only. `door.json` says where it is and holds its token.
import { randomBytes, timingSafeEqual } from "node:crypto";
import { rename, rm, writeFile } from "node:fs/promises";
import { homedir } from "node:os";
import { join } from "node:path";
import { defineFacet, plugin, Routes, sleep, str } from "@agenthail/api";

const Door = plugin("agenthail.door").local("door", { version: 1, params: {}, members: { url: str() } });

export default defineFacet((host) => {
	host.serve(Routes, {
		compose: (table, { report }) => {
			const routes = new Map<string, (typeof table)[number]["value"][number]>();
			for (const { plugin: from, value } of table)
				for (const route of value)
					if (routes.has(route.at)) report({ message: `${route.at} is already taken`, plugins: [from] });
					else routes.set(route.at, route);
			return routes;
		},
	});
	host.serve(Door, (_params, self) => {
		const routes = self.registry(Routes);
		const url = self.writable("");
		self.onLive(async (ctx) => {
			const file = join(process.env.AGENTHAIL_CORE_HOME ?? join(homedir(), ".agenthail", "core"), "door.json");
			const token = randomBytes(32).toString("hex");
			const right = Buffer.from(`Bearer ${token}`);
			const stopped = new AbortController();
			const server = Bun.serve({
				hostname: "127.0.0.1",
				port: 0,
				idleTimeout: 60,
				async fetch(request) {
					const given = Buffer.from(request.headers.get("authorization") ?? "");
					if (given.length !== right.length || !timingSafeEqual(given, right)) return Response.json({ error: "Not allowed." }, { status: 401 });
					const route = routes.value.get(`${request.method} ${new URL(request.url).pathname}`);
					if (!route) return Response.json({ error: "There is nothing here." }, { status: 404 });
					try {
						return await route.handle(request, AbortSignal.any([request.signal, stopped.signal]));
					} catch {
						return Response.json({ error: "The core couldn't do that." }, { status: 500 });
					}
				},
			});
			try {
				await writeFile(`${file}.new`, JSON.stringify({ url: server.url.origin, token }), { mode: 0o600 });
				await rename(`${file}.new`, file);
				url.set(server.url.origin);
				for (;;) await sleep(3_600_000, ctx);
			} finally {
				stopped.abort();
				await server.stop(true);
				// A newer door may already have written its own.
				const now = await Bun.file(file).json().catch(() => null);
				if (now?.token === token) await rm(file, { force: true });
			}
		});
		return { url: self.derive([url], ([value]) => value) };
	});
});
