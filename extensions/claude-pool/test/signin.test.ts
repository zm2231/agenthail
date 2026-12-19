import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { DatabaseSync } from "node:sqlite";
import { test } from "node:test";
import server from "../server.ts";

function fakeProxy(outcome: "ok" | "error") {
  const files = [{ id: "old.json", provider: "claude", email: "old@example.com" }];
  const seen: { method: string; path: string; body?: unknown }[] = [];
  let polls = 0;
  const reply = (status: number, body: unknown) => ({ status, ok: status < 300, json: () => body });
  const fetch = async (mount: string, p: string, init: { method?: string; body?: unknown } = {}) => {
    assert.equal(mount, "proxy");
    seen.push({ method: init.method ?? "GET", path: p, body: init.body });
    if (p === "/v8/management/oauth/auth-url?provider=claude") return reply(200, { status: "ok", url: "https://claude.ai/oauth/authorize?state=st1", state: "st1" });
    if (p === "/v8/management/credentials") return reply(200, { files });
    if (p === "/v8/management/oauth/callback" && init.method === "POST") return reply(200, { status: "ok" });
    if (p === "/v8/management/oauth/status?state=st1") {
      if (++polls < 3) return reply(200, { status: "wait" });
      if (outcome === "error") return reply(200, { status: "error", error: "Failed to exchange authorization code for tokens" });
      if (!files.some((f) => f.id === "new.json")) files.push({ id: "new.json", provider: "claude", email: "new@example.com" });
      return reply(200, { status: "ok" });
    }
    return reply(404, { error: "not found" });
  };
  return { fetch, seen };
}

function load(proxy: ReturnType<typeof fakeProxy>) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "claude-pool-signin-"));
  fs.writeFileSync(path.join(dir, "pool.json"), JSON.stringify({ proxy: "pool" }));
  const actions = new Map<string, (input: unknown) => Promise<any>>();
  try {
    server({
      dir,
      db: new DatabaseSync(":memory:"),
      table: (name: string) => `claude_pool_${name}`,
      log: () => {},
      source: () => {},
      job: () => {},
      action: (name: string, handler: any) => actions.set(name, handler),
      fetch: proxy.fetch,
      call: async () => ({}),
    });
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
  return actions;
}

const REDIRECT = "http://localhost:54545/callback?code=abc%23st1&state=st1";

test("signin-start asks the proxy for a sign-in address without opening its own listener", async () => {
  const proxy = fakeProxy("ok");
  const started = await load(proxy).get("signin-start")!({});
  assert.deepEqual(started, { url: "https://claude.ai/oauth/authorize?state=st1", state: "st1" });
  assert.ok(proxy.seen.every((r) => !r.path.includes("is_webui")));
});

test("signin-finish hands the redirect to the proxy and names the account it added", async () => {
  const proxy = fakeProxy("ok");
  const finished = await load(proxy).get("signin-finish")!({ redirect_url: ` ${REDIRECT}\n` });
  assert.deepEqual(finished, { account: "new@example.com" });
  assert.deepEqual(proxy.seen.find((r) => r.method === "POST"), { method: "POST", path: "/v8/management/oauth/callback", body: { provider: "anthropic", redirect_url: REDIRECT } });
});

test("signin-finish says why the proxy failed the sign-in", async () => {
  await assert.rejects(load(fakeProxy("error")).get("signin-finish")!({ redirect_url: REDIRECT }), /sign-in failed: Failed to exchange authorization code/);
});

test("a pasted address without a code is refused before the proxy is asked", async () => {
  const proxy = fakeProxy("ok");
  const finish = load(proxy).get("signin-finish")!;
  for (const pasted of ["", "abc", "http://localhost:54545/callback?state=st1"]) {
    await assert.rejects(finish({ redirect_url: pasted }), (e: any) => e.code === "invalid");
  }
  assert.deepEqual(proxy.seen, []);
});

test("two sign-ins finishing together both finish and neither names an account it cannot be sure is its own", async () => {
  const files: { id: string; provider: string; email: string }[] = [];
  const polls = new Map<string, number>();
  const reply = (body: unknown) => ({ status: 200, ok: true, json: () => body });
  const fetch = async (_mount: string, p: string) => {
    if (p === "/v8/management/credentials") return reply({ files: [...files] });
    if (p === "/v8/management/oauth/callback") return reply({ status: "ok" });
    const state = new URL(p, "http://proxy").searchParams.get("state")!;
    const n = (polls.get(state) ?? 0) + 1;
    polls.set(state, n);
    if (n < 2) return reply({ status: "wait" });
    if (!files.some((f) => f.id === `${state}.json`)) files.push({ id: `${state}.json`, provider: "claude", email: `${state}@example.com` });
    return reply({ status: "ok" });
  };
  const finish = load({ fetch, seen: [] } as any).get("signin-finish")!;
  const [a, b] = await Promise.all(["a", "b"].map((state) => finish({ redirect_url: `http://localhost:54545/callback?code=x&state=${state}` })));
  assert.deepEqual([a, b], [{ account: null }, { account: null }]);
  assert.deepEqual(files.map((f) => f.id).sort(), ["a.json", "b.json"]);
  assert.deepEqual(await finish({ redirect_url: "http://localhost:54545/callback?code=x&state=c" }), { account: "c@example.com" }, "a later sign-in alone names its account again");
});
