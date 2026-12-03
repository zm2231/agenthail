import type { Credential } from "./proxy.ts";

export interface Window {
  name: string;
  used: number | null;
  ceiling: number | null;
  resetAt: number | null;
}

export interface Account {
  id: string;
  name: string;
  state: "room" | "full" | "disabled" | "unavailable";
  statusMessage: string;
  preference: number;
  observedAt: string | null;
  windows: Window[];
  fullUntil: string | null;
  success: number;
  failed: number;
}

const QUOTA_REASONS = new Set(["quota", "credential_quota"]);

function quotaCooldowns(entry: Credential) {
  return (entry.cooldowns ?? []).filter((c) => QUOTA_REASONS.has(String(c.reason ?? "")));
}

// An account is full while the proxy holds a usage-limit cooldown on it, for
// the whole account or for one model.
export function stateOf(entry: Credential): Account["state"] {
  if (entry.disabled) return "disabled";
  if (quotaCooldowns(entry).length) return "full";
  if (entry.unavailable) return "unavailable";
  return "room";
}

function mergedSignals(entry: Credential): { signals: Record<string, string>; observedAt: string | null } {
  const signals: Record<string, string> = {};
  let observedAt = entry.quota?.observed_at ?? null;
  for (const [k, v] of Object.entries(entry.quota?.signals ?? {})) signals[k.toLowerCase()] = v;
  const newest: Record<string, [string, string]> = {};
  for (const state of Object.values(entry.model_quotas ?? {})) {
    const stamp = state.observed_at ?? "";
    if (!observedAt || stamp > observedAt) observedAt = stamp;
    for (const [k, v] of Object.entries(state.signals ?? {})) {
      const key = k.toLowerCase();
      if (key in signals) continue;
      if (!newest[key] || stamp > newest[key][0]) newest[key] = [stamp, v];
    }
  }
  for (const [k, [, v]] of Object.entries(newest)) signals[k] = v;
  return { signals, observedAt: observedAt || null };
}

function num(v: string | undefined): number | null {
  if (v == null || v === "") return null;
  const n = Number(v);
  return Number.isFinite(n) ? n : null;
}

const WINDOWS: [string, string][] = [
  ["5h", "5h"],
  ["7d", "7d"],
  ["7d_oi", "Fable 7d"],
];

function windows(s: Record<string, string>, ceilings: Record<string, number>): Window[] {
  const out: Window[] = [];
  for (const [key, name] of WINDOWS) {
    const used = num(s[`anthropic-ratelimit-unified-${key}-utilization`]);
    const reset = num(s[`anthropic-ratelimit-unified-${key}-reset`]);
    if (used == null && reset == null) continue;
    out.push({ name, used, ceiling: ceilings[key] != null ? ceilings[key] / 100 : null, resetAt: reset ? reset * 1000 : null });
  }
  return out;
}

export function claudeAccounts(entries: Credential[]): Account[] {
  return entries
    .filter((entry) => entry.provider === "claude")
    .map((entry) => {
      const { signals, observedAt } = mergedSignals(entry);
      const ceilings = Object.fromEntries(Object.entries(entry.quota_ceiling ?? {}).map(([k, v]) => [k.toLowerCase(), Number(v)]));
      const retries = quotaCooldowns(entry).map((c) => String(c.retry_at ?? "")).filter(Boolean).sort();
      return {
        id: entry.id,
        name: entry.email || entry.label || entry.id,
        state: stateOf(entry),
        statusMessage: entry.status_message ?? "",
        preference: Number(entry.quota_preference ?? 0),
        observedAt,
        windows: windows(signals, ceilings),
        fullUntil: retries.at(-1) ?? null,
        success: entry.success,
        failed: entry.failed,
      };
    });
}
