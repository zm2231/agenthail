import type { Context } from "./context.ts";

export async function management<T>(ctx: Context, path: string): Promise<T> {
  const res = await ctx.fetch(`/v8/management/${path}`);
  if (!res.ok) throw new Error(`account proxy ${path.split("?")[0]}: HTTP ${res.status}`);
  return res.json() as T;
}

export interface Signals {
  observed_at?: string;
  signals?: Record<string, string>;
}

export interface Cooldown {
  scope?: string;
  model_key?: string;
  reason?: string;
  retry_at?: string;
}

export interface Credential {
  id: string;
  provider: string;
  email?: string;
  label?: string;
  status_message?: string;
  disabled: boolean;
  unavailable: boolean;
  success: number;
  failed: number;
  cooldowns?: Cooldown[];
  quota?: Signals;
  model_quotas?: Record<string, Signals>;
  quota_ceiling?: Record<string, number>;
  quota_preference?: number;
}

export async function credentials(ctx: Context): Promise<Credential[]> {
  const { files } = await management<{ files: Credential[] }>(ctx, "credentials");
  return files ?? [];
}
