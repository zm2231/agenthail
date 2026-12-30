// The little the tests need beyond Node's own runner.
import assert from "node:assert/strict";
import { createServer } from "node:http";
import type { AddressInfo } from "node:net";
import { after, afterEach, test } from "node:test";
import { setTimeout as sleep } from "node:timers/promises";
import { isDeepStrictEqual } from "node:util";

export { afterEach, sleep, test };

const has = (value: unknown, part: unknown): boolean =>
	part !== null && typeof part === "object" ? value !== null && typeof value === "object" && Object.entries(part).every(([key, one]) => has((value as Record<string, unknown>)[key], one)) : Object.is(value, part);
/** Undefined and left out are the same here. */
const plain = (value: unknown) => (value === undefined ? undefined : JSON.parse(JSON.stringify(value)));

export function expect(value: unknown) {
	const says = (ok: boolean, what: string, wanted: unknown, not: boolean) => {
		if (ok === not) assert.fail(`expected ${JSON.stringify(value)} ${not ? "not " : ""}${what} ${JSON.stringify(wanted)}`);
	};
	const checks = (not: boolean) => ({
		toBe: (wanted: unknown) => says(Object.is(value, wanted), "to be", wanted, not),
		toEqual: (wanted: unknown) => says(isDeepStrictEqual(plain(value), plain(wanted)), "to equal", wanted, not),
		toMatchObject: (wanted: unknown) => says(has(value, wanted), "to match", wanted, not),
		toBeNull: () => says(value === null, "to be", null, not),
		toContain: (wanted: unknown) => says((value as { includes(one: unknown): boolean })?.includes(wanted) === true, "to contain", wanted, not),
	});
	return { ...checks(false), not: checks(true) };
}

/** An HTTP server on this computer that answers with `reply`. */
export async function serve(reply: (request: Request) => Promise<Response>) {
	const server = createServer(async (from, to) => {
		const chunks: Buffer[] = [];
		for await (const chunk of from) chunks.push(chunk as Buffer);
		const headers = Object.entries(from.headers).flatMap(([name, value]) => (typeof value === "string" ? [[name, value] as [string, string]] : []));
		const answer = await reply(new Request(new URL(from.url ?? "/", "http://127.0.0.1"), { method: from.method ?? "GET", headers, ...(chunks.length > 0 && { body: Buffer.concat(chunks) }) }));
		to.writeHead(answer.status, Object.fromEntries(answer.headers)).end(await answer.text());
	});
	await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve));
	const close = () => new Promise<void>((resolve) => { server.closeAllConnections(); server.close(() => resolve()); });
	after(close);
	return { url: `http://127.0.0.1:${(server.address() as AddressInfo).port}`, close };
}
