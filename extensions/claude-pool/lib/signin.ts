export interface Fetched {
  status: number;
  ok: boolean;
  json(): unknown;
}

export interface ProxyCall {
  fetch(path: string, init?: { method?: string; body?: unknown }): Promise<Fetched>;
  sleep(ms: number): Promise<void>;
}

export interface Started {
  url: string;
  state: string;
}

export interface Finished {
  account: string | null;
}

const MANAGEMENT = "/v8/management";
const FINISH_WAIT_MS = 20_000;
const POLL_MS = 500;

async function read(call: ProxyCall, what: string, path: string, init?: { method?: string; body?: unknown }): Promise<Record<string, unknown>> {
  const res = await call.fetch(`${MANAGEMENT}/${path}`, init);
  let body: Record<string, unknown> = {};
  try {
    body = (res.json() ?? {}) as Record<string, unknown>;
  } catch {}
  if (!res.ok) throw new Error(`The account proxy refused to ${what}: ${String(body.error ?? `HTTP ${res.status}`)}`);
  return body;
}

async function claudeAccounts(call: ProxyCall): Promise<Map<string, string>> {
  const { files } = (await read(call, "list its accounts", "credentials")) as { files?: { id: string; provider: string; email?: string; label?: string }[] };
  return new Map((files ?? []).filter((f) => f.provider === "claude").map((f) => [f.id, f.email || f.label || f.id]));
}

// Without is_webui the proxy opens no callback listener; the redirect is caught where the person signs in.
export async function signinStart(call: ProxyCall): Promise<Started> {
  const body = await read(call, "start a sign-in", "oauth/auth-url?provider=claude");
  if (typeof body.url !== "string" || typeof body.state !== "string" || !body.url || !body.state) throw new Error("The account proxy started a sign-in but gave no sign-in address.");
  return { url: body.url, state: body.state };
}

export function redirectState(redirectUrl: string): string {
  let url: URL;
  try {
    url = new URL(redirectUrl.trim());
  } catch {
    throw Object.assign(new Error("Paste the whole address the browser ended on, starting with http://localhost:54545/callback."), { code: "invalid" });
  }
  const state = url.searchParams.get("state") ?? "";
  if (!state || !(url.searchParams.get("code") || url.searchParams.get("error"))) {
    throw Object.assign(new Error("That address has no sign-in code. Paste the whole address the browser ended on after signing in."), { code: "invalid" });
  }
  return state;
}

let finishing = 0;
let overlapped = false;

export async function signinFinish(call: ProxyCall, redirectUrl: string): Promise<Finished> {
  const state = redirectState(redirectUrl);
  if (finishing++ > 0) overlapped = true;
  try {
    return await finish(call, state, redirectUrl);
  } finally {
    if (--finishing === 0) overlapped = false;
  }
}

// Another sign-in finishing at the same time could add the account this one sees, so none is named then.
async function finish(call: ProxyCall, state: string, redirectUrl: string): Promise<Finished> {
  const before = await claudeAccounts(call);
  await read(call, "take the sign-in", "oauth/callback", { method: "POST", body: { provider: "anthropic", redirect_url: redirectUrl.trim() } });
  for (let waited = 0; ; waited += POLL_MS) {
    const status = await read(call, "say how the sign-in went", `oauth/status?state=${encodeURIComponent(state)}`);
    if (status.status === "ok") break;
    if (status.status === "error") throw new Error(`The sign-in failed: ${String(status.error ?? "the proxy gave no reason")}`);
    if (waited >= FINISH_WAIT_MS) throw new Error("The account proxy is still finishing the sign-in. Check its accounts in a minute.");
    await call.sleep(POLL_MS);
  }
  const after = await claudeAccounts(call);
  const added = [...after].filter(([id]) => !before.has(id));
  return { account: !overlapped && added.length === 1 ? added[0][1] : null };
}
