import fs from "node:fs";
import path from "node:path";
import { sqlOn, tables, type Context } from "./lib/context.ts";
import { pollUsageFeed, rollupUsage, usageByModel } from "./lib/usage-feed.ts";
import { watchAccounts } from "./lib/watch.ts";

export function poolProxy(dir: string): string {
  const raw = JSON.parse(fs.readFileSync(path.join(dir, "pool.json"), "utf8")) as { proxy?: unknown };
  return typeof raw.proxy === "string" ? raw.proxy.trim() : "";
}

export default function (ah: any) {
  const proxy = poolProxy(ah.dir);
  const base = { sql: sqlOn(ah.db), t: tables(ah.table), now: () => new Date() };
  const scoped = (signal?: AbortSignal): Context => ({
    ...base,
    fetch: (p) => ah.fetch("proxy", p, { signal }),
    release: async (name) => ((await ah.call("agenthail_limit_release", { proxy: name })) as { released?: string[] }).released ?? [],
  });
  ah.source({
    name: "accounts",
    everySeconds: 15,
    collect: async ({ signal }: { signal?: AbortSignal }) => {
      const watched = await watchAccounts(scoped(signal), proxy);
      if (watched.released.length) ah.log(`${watched.freed.join(", ")} has room again; let ${watched.released.length} stopped session(s) continue`);
      return { proxy, accounts: watched.accounts };
    },
  });
  ah.source({ name: "usage", everySeconds: 60, collect: ({ signal }: { signal?: AbortSignal }) => usageByModel(scoped(signal), Date.now()) });
  ah.job({ name: "usage-feed", everySeconds: 60, run: ({ signal }: { signal?: AbortSignal } = {}) => pollUsageFeed(scoped(signal)) });
  ah.job({ name: "usage-rollup", everySeconds: 3600, run: ({ signal }: { signal?: AbortSignal } = {}) => rollupUsage(scoped(signal)) });
}
