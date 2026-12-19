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
