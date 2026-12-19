import fs from "node:fs";
import path from "node:path";
import { sqlOn, type Context } from "./lib/context.ts";
import type { Credential } from "./lib/proxy.ts";
import { signinFinish, signinStart, type ProxyCall } from "./lib/signin.ts";
import { consoleOf, MOUNT, mountOf } from "./lib/status.ts";
import { watchAccounts } from "./lib/watch.ts";

export function poolProxy(dir: string): string {
  const raw = JSON.parse(fs.readFileSync(path.join(dir, "pool.json"), "utf8")) as { proxy?: unknown };
  return typeof raw.proxy === "string" ? raw.proxy.trim() : "";
}

function message(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

export default function (ah: any) {
  const proxy = poolProxy(ah.dir);
  const ctx: Context = {
    sql: sqlOn(ah.db),
    states: ah.table("accounts"),
    release: async (name) => ((await ah.call("agenthail_limit_release", { proxy: name })) as { released?: string[] }).released ?? [],
  };
  const proxyCall: ProxyCall = { fetch: (p, init) => ah.fetch(MOUNT, p, init), sleep: (ms) => new Promise((done) => setTimeout(done, ms)) };
  ah.action("pool", (input: { on?: unknown }) =>
    ah.call("agenthail_claude_pool", typeof input?.on === "boolean" ? { proxy, on: input.on } : {}),
  );
  ah.action("signin-start", () => signinStart(proxyCall));
  ah.action("signin-finish", (input: { redirect_url?: unknown }) => signinFinish(proxyCall, typeof input?.redirect_url === "string" ? input.redirect_url : ""));
  ah.source({
    name: "proxy",
    everySeconds: 15,
    collect: async ({ signal }: { signal?: AbortSignal }) => {
      const mount = mountOf(ah.dir);
      const status = { proxy, address: mount.upstream, console: consoleOf(ah.dir, ah.id, mount.entry), version: null as string | null, commit: null as string | null };
      let res;
      try {
        res = await ah.fetch(MOUNT, "/v8/management/credentials", { signal });
      } catch (e) {
        if (signal?.aborted) throw e;
        return { ...status, reach: "unreachable", detail: message(e) };
      }
      status.version = res.headers?.["x-cpa-version"] || null;
      status.commit = res.headers?.["x-cpa-commit"] || null;
      if (res.status === 401 || res.status === 403) return { ...status, reach: "refused", detail: `the proxy refused the management key (HTTP ${res.status})` };
      if (!res.ok) return { ...status, reach: "unreachable", detail: `the proxy answered HTTP ${res.status}` };
      const { files } = res.json() as { files?: Credential[] };
      const watched = await watchAccounts(ctx, proxy, files ?? []);
      if (watched.released.length) ah.log(`${watched.freed.join(", ")} has room again; let ${watched.released.length} stopped session(s) continue`);
      return {
        ...status,
        reach: "ok",
        detail: "",
        accounts: watched.accounts.length,
        full: watched.accounts.filter((a) => a.state === "full").length,
      };
    },
  });
}
