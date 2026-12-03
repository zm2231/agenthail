import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { DatabaseSync } from "node:sqlite";
import { test } from "node:test";
import server from "../server.ts";

test("the accounts source reads the proxy through its mount and releases through Agenthail", async () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "claude-pool-"));
  try {
    fs.writeFileSync(path.join(dir, "pool.json"), JSON.stringify({ proxy: "pool" }));
    const sources = new Map<string, any>();
    const jobs: string[] = [];
    const fetched: [string, string][] = [];
    const calls: [string, unknown][] = [];
    let cooldowns: unknown[] = [{ scope: "credential", reason: "credential_quota" }];
    server({
      dir,
      db: new DatabaseSync(":memory:"),
      table: (name: string) => `claude_pool_${name}`,
      log: () => {},
      source: (s: any) => sources.set(s.name, s),
      job: (j: any) => jobs.push(j.name),
      fetch: async (mount: string, p: string) => {
        fetched.push([mount, p]);
        return { status: 200, ok: true, json: () => ({ files: [{ id: "a", provider: "claude", email: "a@example.com", disabled: false, unavailable: false, success: 1, failed: 0, cooldowns }] }) };
      },
      call: async (tool: string, args: unknown) => {
        calls.push([tool, args]);
        return { released: ["worker"] };
      },
    });
    assert.deepEqual([...sources.keys()].sort(), ["accounts", "usage"]);
    assert.deepEqual(jobs.sort(), ["usage-feed", "usage-rollup"]);
    const accounts = sources.get("accounts");
    assert.equal(accounts.everySeconds, 15);
    const first = await accounts.collect({});
    assert.deepEqual([first.proxy, first.accounts[0].state], ["pool", "full"]);
    cooldowns = [];
    await accounts.collect({});
    assert.deepEqual(fetched[0], ["proxy", "/v8/management/credentials"]);
    assert.deepEqual(calls, [["agenthail_limit_release", { proxy: "pool" }]]);
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
});
