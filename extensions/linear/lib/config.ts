export type LedgerState = "open" | "in_progress" | "blocked" | "in_review" | "done" | "closed" | "parked";

export const LEDGER_STATES: LedgerState[] = ["open", "in_progress", "blocked", "in_review", "done", "closed", "parked"];

export type Place = { state: LedgerState; phase?: string };

export type OutboundRule = Place & { linear: string };
export type InboundRule = Place & { linear: string };

export type Winner = "ledger" | "linear";

export type CreateRule = { feature: string; teamId?: string; projectId?: string };

export type Rules = { outbound: OutboundRule[]; inbound: InboundRule[] };

// A profile maps the items carrying its label. A direction it leaves out
// follows the project's rules; linearLabels name the Linear labels that give
// an imported issue the profile.
export type Profile = Partial<Rules> & { label: string; linearLabels: string[] };

export type Mapping = Rules & { profile: string };

export type ProjectConfig = {
  project: string;
  teamId: string;
  teamKey: string;
  label: string;
  winner: Winner;
  outbound: OutboundRule[];
  inbound: InboundRule[];
  create: CreateRule[];
  profiles: Profile[];
};

// Linear's own default workflow. A team with its own states names them in
// its project's config.
export const DEFAULT_OUTBOUND: OutboundRule[] = [
  { state: "open", linear: "Todo" },
  { state: "parked", linear: "Backlog" },
  { state: "in_progress", linear: "In Progress" },
  { state: "in_review", linear: "In Review" },
  { state: "done", linear: "Done" },
  { state: "closed", linear: "Canceled" },
];

export const DEFAULT_INBOUND: InboundRule[] = [
  { linear: "Backlog", state: "parked" },
  { linear: "Todo", state: "open" },
  { linear: "In Progress", state: "in_progress" },
  { linear: "In Review", state: "in_review" },
  { linear: "Done", state: "done" },
  { linear: "Canceled", state: "closed" },
  { linear: "Duplicate", state: "closed" },
];

export const DEFAULT_LABEL = "linear";

function text(value: unknown): string {
  return typeof value === "string" ? value.trim() : "";
}

function place(raw: any, where: string): Place {
  const state = text(raw?.state) as LedgerState;
  if (!LEDGER_STATES.includes(state)) throw new Error(`${where}: state must be one of ${LEDGER_STATES.join(", ")}`);
  const phase = text(raw?.phase);
  return phase ? { state, phase } : { state };
}

function word(raw: unknown, where: string): string {
  const label = text(raw).toLowerCase();
  if (!label || /[\s,]/.test(label) || label.startsWith("linear:")) throw new Error(`${where} is one word, not linear:<id>`);
  return label;
}

function uniqueInbound(inbound: InboundRule[], where: string) {
  const seen = new Set<string>();
  for (const rule of inbound) {
    const key = rule.linear.toLowerCase();
    if (seen.has(key)) throw new Error(`${where} names ${rule.linear} twice`);
    seen.add(key);
  }
}

function rules(raw: unknown, where: string, fallback: OutboundRule[]): OutboundRule[] {
  if (raw === undefined || raw === null) return fallback.map((rule) => ({ ...rule }));
  if (!Array.isArray(raw)) throw new Error(`${where} is a list of rules`);
  return raw.map((rule, i) => {
    const linear = text(rule?.linear);
    if (!linear) throw new Error(`${where}[${i}]: name the Linear state`);
    return { ...place(rule, `${where}[${i}]`), linear };
  });
}

export function normalizeConfig(raw: any): ProjectConfig {
  const project = text(raw?.project);
  const teamId = text(raw?.teamId);
  const teamKey = text(raw?.teamKey).toUpperCase();
  if (!project) throw new Error("name the project");
  if (!teamId && !teamKey) throw new Error("name the Linear team by key or id");
  const winner = raw?.winner === "linear" ? "linear" : raw?.winner === undefined || raw?.winner === "ledger" ? "ledger" : null;
  if (!winner) throw new Error("winner is ledger or linear");
  const label = word(text(raw?.label) || DEFAULT_LABEL, "the shareable label");
  const outbound = rules(raw?.outbound, "outbound", DEFAULT_OUTBOUND);
  const inbound = rules(raw?.inbound, "inbound", DEFAULT_INBOUND);
  uniqueInbound(inbound, "inbound");
  if (raw?.profiles != null && !Array.isArray(raw.profiles)) throw new Error("profiles is a list");
  const labels = new Set<string>();
  const profiles: Profile[] = (raw?.profiles ?? []).map((p: any, i: number) => {
    const where = `profiles[${i}]`;
    const name = word(p?.label, `${where}.label`);
    if (name === label) throw new Error(`${where}: ${name} is the shareable label`);
    if (labels.has(name)) throw new Error(`profiles name ${name} twice`);
    labels.add(name);
    if (p?.outbound == null && p?.inbound == null) throw new Error(`${where}: give outbound or inbound rules`);
    if (p?.linearLabels != null && !Array.isArray(p.linearLabels)) throw new Error(`${where}.linearLabels is a list`);
    const profile: Profile = { label: name, linearLabels: (p?.linearLabels ?? []).map(text).filter(Boolean) };
    if (p?.outbound != null) profile.outbound = rules(p.outbound, `${where}.outbound`, []);
    if (p?.inbound != null) {
      profile.inbound = rules(p.inbound, `${where}.inbound`, []);
      uniqueInbound(profile.inbound, `${where}.inbound`);
    }
    return profile;
  });
  const create = (Array.isArray(raw?.create) ? raw.create : []).map((rule: any, i: number) => {
    const feature = text(rule?.feature);
    if (!feature) throw new Error(`create[${i}]: name the feature item`);
    const out: CreateRule = { feature };
    if (text(rule?.teamId)) out.teamId = text(rule.teamId);
    if (text(rule?.projectId)) out.projectId = text(rule.projectId);
    return out;
  });
  return { project, teamId, teamKey, label, winner, outbound, inbound, create, profiles };
}

export function mappingFor(config: ProjectConfig, labels: string[]): Mapping {
  const profile = config.profiles.find((p) => labels.includes(p.label));
  return { profile: profile?.label ?? "", outbound: profile?.outbound ?? config.outbound, inbound: profile?.inbound ?? config.inbound };
}

export function profileForIssue(config: ProjectConfig, linearLabels: string[]): Profile | undefined {
  const names = new Set(linearLabels.map((l) => l.toLowerCase()));
  return config.profiles.find((p) => p.linearLabels.some((l) => names.has(l.toLowerCase())));
}

export function linearFor(config: Rules, at: Place): string | undefined {
  const exact = config.outbound.find((rule) => rule.state === at.state && rule.phase && rule.phase === at.phase);
  return (exact ?? config.outbound.find((rule) => rule.state === at.state && !rule.phase))?.linear;
}

export function placeFor(config: Rules, linear: string): Place | undefined {
  const rule = config.inbound.find((r) => r.linear.toLowerCase() === linear.toLowerCase());
  if (!rule) return undefined;
  return rule.phase ? { state: rule.state, phase: rule.phase } : { state: rule.state };
}

export function samePlace(at: Place, want: Place): boolean {
  return at.state === want.state && (!want.phase || want.phase === at.phase);
}

export function placeKey(at: Place): string {
  return at.phase ? `${at.state}:${at.phase}` : at.state;
}

export function linkLabel(identifier: string): string {
  return `linear:${identifier.toLowerCase()}`;
}
