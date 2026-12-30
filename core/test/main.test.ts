import { expect, test } from "bun:test";
import { mkdtemp, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";

test("the core reaches this computer past a proxy, runs once per home, and goes when the app does", async () => {
	const home = await mkdtemp(join(tmpdir(), "agenthail-main-"));
	const [service, proxy] = [[] as string[], [] as string[]];
	const reply = (seen: string[]) => (request: Request) => {
		seen.push(new URL(request.url).pathname);
		return Response.json({ host: { name: "mini" }, hosts: [], decisions: [] });
	};
	const servers = [Bun.serve({ hostname: "127.0.0.1", port: 0, fetch: reply(service) }), Bun.serve({ hostname: "127.0.0.1", port: 0, fetch: reply(proxy) })];
	await writeFile(join(home, "token"), "t");
	await writeFile(join(home, "agenthail"), "#!/bin/sh\necho '{\"sessions\":[]}'\n", { mode: 0o755 });
	const env = {
		...process.env, NO_PROXY: "", no_proxy: "", HTTP_PROXY: servers[1]!.url.origin, http_proxy: servers[1]!.url.origin,
		AGENTHAIL_CORE_HOME: home, AGENTHAIL_PLUGINS: join(home, "own"), AGENTHAIL_CORE_FOLLOW: "1", AGENTHAIL_URL: servers[0]!.url.origin,
		AGENTHAIL_TOKEN_FILE: join(home, "token"), AGENTHAIL_BIN: join(home, "agenthail"),
	};
	const run = () => Bun.spawn([process.env.AGENTHAIL_NODE ?? "node", "--no-warnings", join(import.meta.dir, "../src/main.ts")], { env, stdin: "pipe", stdout: "ignore", stderr: "ignore" });
	const both = [run(), run()];
	const second = await Promise.race(both.map((one) => one.exited.then(() => one)));
	const core = both.find((one) => one !== second)!;
	try {
		expect(second.exitCode).toBe(3);
		while (!service.includes("/api/v1/decisions")) await Bun.sleep(10);
		expect(proxy).toEqual([]);
		expect(await run().exited).toBe(3);
		expect(await Bun.file(join(home, "door.json")).exists()).toBe(true);
		core.stdin.end();
		expect(await core.exited).toBe(0);
		expect(await Bun.file(join(home, "door.json")).exists()).toBe(false);
	} finally {
		core.kill(9);
		for (const server of servers) await server.stop(true);
		await rm(home, { recursive: true, force: true });
	}
});
