import type { Credential } from "./proxy.ts";

export interface Account {
  id: string;
  name: string;
  state: "room" | "full" | "disabled" | "unavailable";
}

const QUOTA_REASONS = new Set(["quota", "credential_quota"]);

// An account is full while the proxy holds a usage-limit cooldown on it, for
// the whole account or for one model.
export function stateOf(entry: Credential): Account["state"] {
  if (entry.disabled) return "disabled";
  if ((entry.cooldowns ?? []).some((c) => QUOTA_REASONS.has(String(c.reason ?? "")))) return "full";
  if (entry.unavailable) return "unavailable";
  return "room";
}

export function claudeAccounts(entries: Credential[]): Account[] {
  return entries
    .filter((entry) => entry.provider === "claude")
    .map((entry) => ({ id: entry.id, name: entry.email || entry.label || entry.id, state: stateOf(entry) }));
}
