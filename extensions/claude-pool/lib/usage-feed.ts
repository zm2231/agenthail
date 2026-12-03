import type { Context } from "./context.ts";
import { management } from "./proxy.ts";

interface Tokens {
  input_tokens?: number;
  output_tokens?: number;
  reasoning_tokens?: number;
  cache_read_tokens?: number;
  cached_tokens?: number;
  cache_creation_tokens?: number;
  total_tokens?: number;
}

interface UsageRecord {
  timestamp?: string;
  latency_ms?: number;
  ttft_ms?: number;
  auth_index?: string;
  provider?: string;
  model?: string;
  endpoint?: string;
  failed?: boolean;
  stream?: boolean;
  reasoning_effort?: string;
  tokens?: Tokens;
  fail?: { status_code?: number; code?: string };
}

interface FeedPage {
  epoch: string;
  oldest: number;
  latest: number;
  gap: boolean;
  events: { seq: number; record: UsageRecord }[];
}

const PAGE = 1000;
const RETAIN_DAYS = 30;
const DAILY_RETAIN_DAYS = 365;

export function ensureUsageTables(ctx: Context) {
  ctx.sql.run(`CREATE TABLE IF NOT EXISTS ${ctx.t.requests} (
    epoch TEXT NOT NULL, seq INTEGER NOT NULL, ts INTEGER NOT NULL,
    provider TEXT, model TEXT, auth_index TEXT, endpoint TEXT, reasoning_effort TEXT,
    failed INTEGER NOT NULL, status INTEGER, stream INTEGER, latency_ms INTEGER, ttft_ms INTEGER,
    input INTEGER, output INTEGER, reasoning INTEGER, cache_read INTEGER, cache_creation INTEGER, total INTEGER,
    PRIMARY KEY (epoch, seq))`);
  ctx.sql.run(`CREATE INDEX IF NOT EXISTS ${ctx.t.requests}_ts ON ${ctx.t.requests} (ts)`);
  ctx.sql.run(`CREATE TABLE IF NOT EXISTS ${ctx.t.cursor} (id INTEGER PRIMARY KEY CHECK (id = 1), epoch TEXT NOT NULL, seq INTEGER NOT NULL)`);
  ctx.sql.run(`CREATE TABLE IF NOT EXISTS ${ctx.t.gaps} (ts INTEGER NOT NULL, epoch TEXT NOT NULL, after INTEGER NOT NULL, oldest INTEGER NOT NULL)`);
  ctx.sql.run(`CREATE TABLE IF NOT EXISTS ${ctx.t.daily} (
    day TEXT NOT NULL, provider TEXT NOT NULL, model TEXT NOT NULL, auth_index TEXT NOT NULL,
    requests INTEGER NOT NULL, failed INTEGER NOT NULL, rate_limited INTEGER NOT NULL,
    input INTEGER NOT NULL, output INTEGER NOT NULL, reasoning INTEGER NOT NULL,
    cache_read INTEGER NOT NULL, cache_creation INTEGER NOT NULL, total INTEGER NOT NULL,
    PRIMARY KEY (day, provider, model, auth_index))`);
}

function n(v: number | undefined): number {
  return Number.isFinite(v) ? Number(v) : 0;
}

function store(ctx: Context, epoch: string, seq: number, r: UsageRecord) {
  const t = r.tokens ?? {};
  const ts = Date.parse(r.timestamp ?? "") || Date.now();
  ctx.sql.run(
    `INSERT OR IGNORE INTO ${ctx.t.requests} VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`,
    epoch, seq, ts, r.provider ?? "unknown", r.model ?? "unknown", r.auth_index ?? "", r.endpoint ?? "", r.reasoning_effort ?? "",
    r.failed ? 1 : 0, r.fail?.status_code ?? null, r.stream ? 1 : 0, n(r.latency_ms), n(r.ttft_ms),
    n(t.input_tokens), n(t.output_tokens), n(t.reasoning_tokens), n(t.cache_read_tokens ?? t.cached_tokens), n(t.cache_creation_tokens), n(t.total_tokens),
  );
}

let feedError: string | null = null;

export async function pollUsageFeed(ctx: Context): Promise<number> {
  try {
    const stored = await readUsageFeed(ctx);
    feedError = null;
    return stored;
  } catch (e) {
    feedError = e instanceof Error ? e.message : String(e);
    throw e;
  }
}

async function readUsageFeed(ctx: Context): Promise<number> {
  ensureUsageTables(ctx);
  const cursor = ctx.sql.all<{ epoch: string; seq: number }>(`SELECT epoch, seq FROM ${ctx.t.cursor} WHERE id = 1`)[0];
  let epoch = cursor?.epoch ?? "";
  let after = cursor?.seq ?? 0;
  let stored = 0;
  for (;;) {
    const page = await management<FeedPage>(ctx, `observability/usage/events?after=${after}&limit=${PAGE}`);
    if (page.epoch !== epoch && after !== 0) {
      after = 0;
      epoch = page.epoch;
      continue;
    }
    epoch = page.epoch;
    const from = after;
    if (page.events.length) after = page.events[page.events.length - 1].seq;
    ctx.sql.tx(() => {
      if (page.gap && cursor) ctx.sql.run(`INSERT INTO ${ctx.t.gaps} VALUES (?, ?, ?, ?)`, Date.now(), epoch, from, page.oldest);
      for (const ev of page.events) store(ctx, epoch, ev.seq, ev.record);
      ctx.sql.run(`INSERT INTO ${ctx.t.cursor} (id, epoch, seq) VALUES (1, ?, ?) ON CONFLICT (id) DO UPDATE SET epoch = excluded.epoch, seq = excluded.seq`, epoch, after);
    });
    stored += page.events.length;
    if (page.events.length < PAGE) return stored;
  }
}

export function rollupDays(ctx: Context, fromDay: string) {
  ensureUsageTables(ctx);
  ctx.sql.run(`DELETE FROM ${ctx.t.daily} WHERE day >= ?`, fromDay);
  ctx.sql.run(
    `INSERT INTO ${ctx.t.daily}
     SELECT date(ts / 1000, 'unixepoch') AS day, provider, model, auth_index,
       COUNT(*), SUM(failed), SUM(CASE WHEN status = 429 THEN 1 ELSE 0 END),
       SUM(input), SUM(output), SUM(reasoning), SUM(cache_read), SUM(cache_creation), SUM(total)
     FROM ${ctx.t.requests} WHERE date(ts / 1000, 'unixepoch') >= ?
     GROUP BY day, provider, model, auth_index`,
    fromDay,
  );
}

function dayOf(ms: number): string {
  return new Date(ms).toISOString().slice(0, 10);
}

export function pruneRequests(ctx: Context, now: number) {
  const cutoff = now - RETAIN_DAYS * 24 * 3600 * 1000;
  ctx.sql.run(`DELETE FROM ${ctx.t.requests} WHERE ts < ?`, cutoff);
  ctx.sql.run(`DELETE FROM ${ctx.t.gaps} WHERE ts < ?`, cutoff);
  ctx.sql.run(`DELETE FROM ${ctx.t.daily} WHERE day < ?`, dayOf(now - DAILY_RETAIN_DAYS * 24 * 3600 * 1000));
}

export async function rollupUsage(ctx: Context) {
  const now = ctx.now().getTime();
  rollupDays(ctx, dayOf(now - 24 * 3600 * 1000));
  pruneRequests(ctx, now);
}

export interface UsageRow {
  provider: string;
  model: string;
  day: number;
  dayTokens: number;
  dayFailed: number;
  week: number;
  weekTokens: number;
  weekLimited: number;
}

export function usageByModel(ctx: Context, now: number): UsageRow[] {
  if (feedError) throw new Error(`the usage feed is failing: ${feedError}`);
  ensureUsageTables(ctx);
  return ctx.sql.all<UsageRow>(
    `SELECT provider, model,
       SUM(CASE WHEN ts >= ?1 THEN 1 ELSE 0 END) AS day,
       SUM(CASE WHEN ts >= ?1 THEN total ELSE 0 END) AS dayTokens,
       SUM(CASE WHEN ts >= ?1 THEN failed ELSE 0 END) AS dayFailed,
       COUNT(*) AS week, SUM(total) AS weekTokens,
       SUM(CASE WHEN status = 429 THEN 1 ELSE 0 END) AS weekLimited
     FROM ${ctx.t.requests} WHERE ts >= ?2 GROUP BY provider, model ORDER BY weekTokens DESC`,
    now - 24 * 3600 * 1000,
    now - 7 * 24 * 3600 * 1000,
  );
}
