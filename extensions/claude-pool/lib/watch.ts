import type { Context } from "./context.ts";
import { claudeAccounts, type Account } from "./accounts.ts";
import { credentials } from "./proxy.ts";

export interface Watched {
  accounts: Account[];
  freed: string[];
  released: string[];
}

function ensure(ctx: Context) {
  ctx.sql.run(`CREATE TABLE IF NOT EXISTS ${ctx.t.accounts} (id TEXT PRIMARY KEY, state TEXT NOT NULL)`);
}

// States are kept in the store, so a reload neither misses nor repeats a
// change, and a release that fails is tried again on the next read.
export async function watchAccounts(ctx: Context, proxy: string): Promise<Watched> {
  ensure(ctx);
  const accounts = claudeAccounts(await credentials(ctx));
  const before = new Map(ctx.sql.all<{ id: string; state: string }>(`SELECT id, state FROM ${ctx.t.accounts}`).map((row) => [row.id, row.state]));
  const freed = accounts.filter((account) => account.state === "room" && before.get(account.id) === "full").map((account) => account.name);
  const released = freed.length && proxy ? await ctx.release(proxy) : [];
  ctx.sql.tx(() => {
    ctx.sql.run(`DELETE FROM ${ctx.t.accounts}`);
    for (const account of accounts) ctx.sql.run(`INSERT INTO ${ctx.t.accounts} VALUES (?, ?)`, account.id, account.state);
  });
  return { accounts, freed, released };
}
