// One HTTP server for every plugin's routes, on this computer only. `door.json` says where it is and holds its token.
import { randomBytes, timingSafeEqual } from "node:crypto";
import { readFile, rename, rm, writeFile } from "node:fs/promises";
import { createServer } from "node:http";
import type { AddressInfo } from "node:net";
import { homedir } from "node:os";
import { join } from "node:path";
import { defineFacet, plugin, Routes, sleep, str } from "@agenthail/api";

const Door = plugin("agenthail.door").local("door", { version: 1, params: {}, members: { url: str() } });

/** The most a caller may send. */
const MOST = 4 * 1024 * 1024;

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
			const answer = async (request: Request, signal: AbortSignal): Promise<Response> => {
				const given = Buffer.from(request.headers.get("authorization") ?? "");
				if (given.length !== right.length || !timingSafeEqual(given, right)) return Response.json({ error: "Not allowed." }, { status: 401 });
				const route = routes.value.get(`${request.method} ${new URL(request.url).pathname}`);
				if (!route) return Response.json({ error: "There is nothing here." }, { status: 404 });
				return route.handle(request, signal).catch(() => Response.json({ error: "The core couldn't do that." }, { status: 500 }));
			};
			const server = createServer((from, to) => {
				const gone = new AbortController();
				to.on("close", () => gone.abort());
				void (async () => {
					const chunks: Buffer[] = [];
					let size = 0;
					for await (const chunk of from as AsyncIterable<Buffer>) {
						size += chunk.length;
						if (size > MOST) return void to.writeHead(413).end();
						chunks.push(chunk);
					}
					const headers = { authorization: from.headers.authorization ?? "", "content-type": from.headers["content-type"] ?? "" };
					const body = chunks.length > 0 ? { body: Buffer.concat(chunks) } : {};
					const reply = await answer(new Request(new URL(from.url ?? "/", "http://127.0.0.1"), { method: from.method ?? "GET", headers, ...body }), AbortSignal.any([gone.signal, stopped.signal]));
					to.writeHead(reply.status, Object.fromEntries(reply.headers)).end(Buffer.from(await reply.arrayBuffer()));
				})().catch(() => to.destroy());
			});
			await new Promise<void>((resolve, reject) => server.once("error", reject).listen(0, "127.0.0.1", resolve));
			const origin = `http://127.0.0.1:${(server.address() as AddressInfo).port}`;
			try {
				await writeFile(`${file}.new`, JSON.stringify({ url: origin, token }), { mode: 0o600 });
				await rename(`${file}.new`, file);
				url.set(origin);
				for (;;) await sleep(3_600_000, ctx);
			} finally {
				stopped.abort();
				server.closeAllConnections();
				await new Promise((resolve) => server.close(resolve));
				// A newer door may already have written its own.
				const now = await readFile(file, "utf8").then(JSON.parse, () => null);
				if (now?.token === token) await rm(file, { force: true });
			}
		});
		return { url: self.derive([url], ([value]) => value) };
	});
});
