import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { DatabaseSync } from "node:sqlite";
import { test } from "node:test";
import { sqlOn, tables, type Context } from "../lib/context.ts";
import type { Credential } from "../lib/proxy.ts";
import { watchAccounts } from "../lib/watch.ts";
import { poolProxy } from "../server.ts";

function account(id: string, extra: Partial<Credential> = {}): Credential {
  return { id, provider: "claude", email: `${id}@example.com`, disabled: false, unavailable: false, success: 0, failed: 0, ...extra };
}

const full = { cooldowns: [{ scope: "credential", reason: "credential_quota", retry_at: "2026-12-05T10:00:00Z" }] };

function pool() {
  const db = new DatabaseSync(":memory:");
  let files: Credential[] = [];
  let failRelease = false;
  const releases: string[] = [];
  const ctx: Context = {
    sql: sqlOn(db),
    t: tables((name) => `pool_${name}`),
    now: () => new Date(),
    fetch: async (p) => {
      assert.equal(p, "/v8/management/credentials");
      return { status: 200, ok: true, json: () => ({ files }) };
    },
    release: async (proxy) => {
      if (failRelease) throw new Error("the daemon is restarting");
      releases.push(proxy);
      return ["stopped-session"];
    },
  };
  return {
    ctx,
    releases,
    set: (next: Credential[]) => void (files = next),
    failing: (on: boolean) => void (failRelease = on),
  };
}

test("an account that was full and has room again lets the stopped sessions go, once", async () => {
  const p = pool();
  p.set([account("a", full), account("b")]);
  assert.deepEqual((await watchAccounts(p.ctx, "shared")).released, []);
  p.set([account("a"), account("b")]);
  const freed = await watchAccounts(p.ctx, "shared");
  assert.deepEqual([freed.freed, freed.released, p.releases], [["a@example.com"], ["stopped-session"], ["shared"]]);
  await watchAccounts(p.ctx, "shared");
  assert.deepEqual(p.releases, ["shared"], "the same change is acted on once");
});

test("accounts seen for the first time, or filling up, let nothing go", async () => {
  const p = pool();
  p.set([account("a")]);
  await watchAccounts(p.ctx, "shared");
  p.set([account("a", full), account("new")]);
  await watchAccounts(p.ctx, "shared");
  assert.deepEqual(p.releases, []);
});

test("a model's usage limit counts as full and other cooldowns do not", async () => {
  const p = pool();
  p.set([account("a", { cooldowns: [{ scope: "model", model_key: "claude-fable", reason: "quota" }] }), account("b", { cooldowns: [{ scope: "model", reason: "unauthorized" }] })]);
  const first = await watchAccounts(p.ctx, "shared");
  assert.deepEqual(first.accounts.map((a) => a.state), ["full", "room"]);
  p.set([account("a"), account("b")]);
  await watchAccounts(p.ctx, "shared");
  assert.deepEqual(p.releases, ["shared"]);
});

test("an account that is turned off or unavailable after its limit does not count as having room", async () => {
  const p = pool();
  p.set([account("a", full), account("b", full)]);
  await watchAccounts(p.ctx, "shared");
  p.set([account("a", { disabled: true }), account("b", { unavailable: true })]);
  await watchAccounts(p.ctx, "shared");
  assert.deepEqual(p.releases, []);
});

test("a release that fails is tried again on the next read", async () => {
  const p = pool();
  p.set([account("a", full)]);
  await watchAccounts(p.ctx, "shared");
  p.set([account("a")]);
  p.failing(true);
  await assert.rejects(watchAccounts(p.ctx, "shared"), /restarting/);
  p.failing(false);
  await watchAccounts(p.ctx, "shared");
  assert.deepEqual(p.releases, ["shared"]);
});

test("the pool names the proxy whose sessions it lets go", () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "claude-pool-"));
  try {
    fs.writeFileSync(path.join(dir, "pool.json"), JSON.stringify({ proxy: " forge " }));
    assert.equal(poolProxy(dir), "forge");
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
});
