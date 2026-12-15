import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { DatabaseSync } from "node:sqlite";
import { test } from "node:test";
import server from "../server.ts";

const MANIFEST = { label: "Claude account pool", mounts: [{ name: "proxy", label: "Account proxy", upstream: "http://100.64.0.1:8317", entry: "/management.html" }] };

function fullAccount(full: boolean) {
  return { id: "a", provider: "claude", email: "a@example.com", disabled: false, unavailable: false, success: 1, failed: 0, cooldowns: full ? [{ scope: "credential", reason: "credential_quota" }] : [] };
}

function load(answer: (p: string) => Promise<any>) {
  const home = fs.mkdtempSync(path.join(os.tmpdir(), "claude-pool-"));
  const dir = path.join(home, "extensions", "claude-pool");
  fs.mkdirSync(dir, { recursive: true });
  fs.mkdirSync(path.join(home, "extensions-data"));
  fs.writeFileSync(path.join(dir, "pool.json"), JSON.stringify({ proxy: "pool" }));
  fs.writeFileSync(path.join(dir, "extension.json"), JSON.stringify(MANIFEST));
  const sources = new Map<string, any>();
  const jobs: string[] = [];
  const calls: [string, unknown][] = [];
  const actions = new Map<string, (input: any) => any>();
  const fetched: [string, string][] = [];
  server({
    id: "claude-pool",
    dir,
    db: new DatabaseSync(":memory:"),
    table: (name: string) => `claude_pool_${name}`,
    log: () => {},
    source: (s: any) => sources.set(s.name, s),
    job: (j: any) => jobs.push(j.name),
    action: (name: string, run: (input: any) => any) => actions.set(name, run),
    fetch: async (mount: string, p: string) => {
      fetched.push([mount, p]);
      return answer(p);
    },
    call: async (tool: string, args: unknown) => {
      calls.push([tool, args]);
      return tool === "agenthail_claude_pool" ? { proxy: "pool", on: (args as { on?: boolean }).on ?? false } : { released: ["worker"] };
    },
  });
  return { home, sources, jobs, calls, actions, fetched, done: () => fs.rmSync(home, { recursive: true, force: true }) };
}

function reply(status: number, body: unknown) {
  return { status, ok: status >= 200 && status < 300, headers: { "x-cpa-version": "v8.2.0", "x-cpa-commit": "76a08dd2" }, json: () => body };
}

test("the proxy source reports the linked proxy and lets stopped sessions go when an account has room again", async () => {
  let full = true;
  const ext = load(async () => reply(200, { files: [fullAccount(full)] }));
  try {
    assert.deepEqual([...ext.sources.keys()], ["proxy"]);
    assert.deepEqual(ext.jobs, []);
    const source = ext.sources.get("proxy");
    assert.equal(source.everySeconds, 15);
    const first = await source.collect({});
    assert.deepEqual(
      [first.reach, first.address, first.version, first.commit, first.accounts, first.full],
      ["ok", "http://100.64.0.1:8317", "v8.2.0", "76a08dd2", 1, 1],
    );
    full = false;
    await source.collect({});
    assert.deepEqual(ext.fetched[0], ["proxy", "/v8/management/credentials"]);
    assert.deepEqual(ext.calls, [["agenthail_limit_release", { proxy: "pool" }]]);
  } finally {
    ext.done();
  }
});

test("a proxy that cannot be reached or refuses the key is reported, not thrown", async () => {
  let answer: () => Promise<any> = async () => {
    throw Object.assign(new Error("dial tcp 100.64.0.1:8317: connection refused"), { code: "upstream" });
  };
  const ext = load(() => answer());
  try {
    const source = ext.sources.get("proxy");
    const down = await source.collect({});
    assert.deepEqual([down.reach, down.detail, down.version], ["unreachable", "dial tcp 100.64.0.1:8317: connection refused", null]);
    answer = async () => reply(401, { error: "invalid management key" });
    const refused = await source.collect({});
    assert.deepEqual([refused.reach, refused.version], ["refused", "v8.2.0"]);
    assert.deepEqual(ext.calls, []);
  } finally {
    ext.done();
  }
});

test("the console link uses the ports the daemon recorded for the page and the mount", async () => {
  const ext = load(async () => reply(200, { files: [] }));
  try {
    const source = ext.sources.get("proxy");
    assert.equal((await source.collect({})).console, null);
    fs.writeFileSync(path.join(ext.home, "extensions-data", "mounts.json"), JSON.stringify({ "claude-pool": { port: 34133 }, "claude-pool/proxy": { port: 45305, published: true } }));
    assert.deepEqual((await source.collect({})).console, { port: 45305, pagePort: 34133, entry: "/management.html" });
  } finally {
    ext.done();
  }
});

test("the pool switch turns the pool on and off for the proxy pool.json names, and reads it without changing it", async () => {
  const ext = load(async () => reply(200, { files: [] }));
  try {
    const pool = ext.actions.get("pool")!;
    assert.deepEqual(await pool({ on: true }), { proxy: "pool", on: true });
    assert.deepEqual(await pool({}), { proxy: "pool", on: false });
    await pool({ on: false });
    assert.deepEqual(ext.calls, [
      ["agenthail_claude_pool", { proxy: "pool", on: true }],
      ["agenthail_claude_pool", {}],
      ["agenthail_claude_pool", { proxy: "pool", on: false }],
    ]);
  } finally {
    ext.done();
  }
});
