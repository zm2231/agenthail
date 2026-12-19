import type { Context } from "./context.ts";
import { claudeAccounts, type Account } from "./accounts.ts";
import type { Credential } from "./proxy.ts";

export interface Watched {
  accounts: Account[];
  freed: string[];
  released: string[];
}

// States are kept in the store, so a reload neither misses nor repeats a
// change, and a release that fails is tried again on the next read.
export async function watchAccounts(ctx: Context, proxy: string, credentials: Credential[]): Promise<Watched> {
  ctx.sql.run(`CREATE TABLE IF NOT EXISTS ${ctx.states} (id TEXT PRIMARY KEY, state TEXT NOT NULL)`);
  const accounts = claudeAccounts(credentials);
  const before = new Map(ctx.sql.all<{ id: string; state: string }>(`SELECT id, state FROM ${ctx.states}`).map((row) => [row.id, row.state]));
  const freed = accounts.filter((account) => account.state === "room" && before.get(account.id) === "full").map((account) => account.name);
  const released = freed.length && proxy ? await ctx.release(proxy) : [];
  ctx.sql.tx(() => {
    ctx.sql.run(`DELETE FROM ${ctx.states}`);
    for (const account of accounts) ctx.sql.run(`INSERT INTO ${ctx.states} VALUES (?, ?)`, account.id, account.state);
  });
  return { accounts, freed, released };
}
