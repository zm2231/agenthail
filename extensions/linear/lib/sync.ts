import crypto from "node:crypto";
import { createRuleFor, keepCutoffs, linearFor, linkLabel, mappingFor, normalizeConfig, placeFor, placeKey, profileForIssue, samePlace, type CreateRule, type Place, type ProjectConfig } from "./config.ts";
import { placeOf, type Item, type Ledger } from "./ledger.ts";
import { issueRef, type Linear, type LinearIssue, type LinearState, type Presence } from "./linear.ts";
import { SHARED_NOTE, type Link, type Store } from "./store.ts";

export type Deps = { ledger: Ledger; linear: Linear; store: Store; actor: string; now: () => Date };

export type Plan = { steps: Record<string, unknown>[] } | { gated: string };

const SETTLED = new Set(["done", "closed", "deleted"]);
const PR_LINE = /^PR (?:opened|merged|closed unmerged): (https?:\/\/\S+)/;
const POLL_OVERLAP_MS = 2 * 60 * 1000;
const NOTE_LIMIT = 4000;

function clip(text: string): string {
  const chars = [...text];
  return chars.length <= NOTE_LIMIT ? text : `${chars.slice(0, NOTE_LIMIT - 1).join("")}…`;
}

export class SyncError extends Error {
  code: string;
  constructor(code: string, message: string) {
    super(message);
    this.code = code;
  }
}

// The steps that bring an item to where Linear put it, using only moves an
// outside tool may make. Where only the holder or a reviewer moves the item,
// it says why instead.
export function planInbound(item: Item, target: Place, identifier: string, linearName: string): Plan {
  const at = placeOf(item);
  if (samePlace(at, target)) return { steps: [] };
  const where = `${linearName} in Linear (${identifier})`;
  const holder = "only the session holding it moves it there, and review settles it";
  if (item.state === "deleted") return { gated: "the ledger item is deleted" };
  if (target.state === item.state) return { gated: `Linear's ${linearName} is the ${target.phase} phase, which ${holder}` };
  if (item.state === "in_review" && target.state !== "closed") return { gated: `the item is in review; ${holder}` };
  const reopen = item.state === "done" || item.state === "closed" ? [{ action: "reopen" }] : [];
  switch (target.state) {
    case "in_progress":
    case "in_review":
      return { gated: `${target.state.replace("_", " ")} is where ${holder}` };
    case "open":
      if (item.state === "in_progress") return { gated: `the item is claimed; ${holder}` };
      if (item.state === "parked") return { steps: [{ action: "unpark" }] };
      if (item.state === "blocked") return { steps: [{ action: "unblock" }] };
      return { steps: reopen };
    case "blocked": {
      const block = { action: "block", reason: `Waiting: ${where}` };
      if (item.state === "parked") return { steps: [{ action: "unpark" }, block] };
      return { steps: [...reopen, block] };
    }
    case "parked": {
      if (item.state === "in_progress") return { gated: `the item is claimed; only its holder sets it aside` };
      return { steps: [...reopen, { action: "park", park: { kind: "later", why: where } }] };
    }
    case "closed":
      return { steps: [...reopen, { action: "close", reason: `obsolete: ${where}` }] };
    case "done":
      if (item.assignee || item.state === "in_progress") return { gated: `the item is claimed; claimed work is finished through submit and review` };
      if (item.clauseId) return { gated: `the person asked for this item; it is finished through review, not from Linear` };
      return { steps: [...reopen, { action: "close", reason: `done: ${where}` }] };
  }
  return { gated: `the ledger has no ${target.state}` };
}

export async function configure(deps: Deps, raw: unknown): Promise<{ config: ProjectConfig; states: LinearState[] }> {
  const config = normalizeConfig(raw);
  config.project = await deps.ledger.key(config.project);
  const team = await deps.linear.team(config.teamKey, config.teamId);
  config.teamId = team.id;
  config.teamKey = team.key;
  const names = new Set(team.states.map((s) => s.name.toLowerCase()));
  const known = (rule: { linear: string }) => names.has(rule.linear.toLowerCase());
  const given = raw as { outbound?: unknown; inbound?: unknown };
  if (given?.outbound == null) config.outbound = config.outbound.filter(known);
  if (given?.inbound == null) config.inbound = config.inbound.filter(known);
  const profileRules = config.profiles.flatMap((p) => [...(p.outbound ?? []), ...(p.inbound ?? [])]);
  for (const rule of [...config.outbound, ...config.inbound, ...profileRules]) {
    if (!names.has(rule.linear.toLowerCase())) throw new SyncError("invalid", `team ${team.key} has no state ${rule.linear}; it has ${team.states.map((s) => s.name).join(", ")}`);
  }
  keepCutoffs(config, deps.store.saved(config.project)?.config, cutoff(deps));
  deps.store.saveConfig(config, team.states);
  return { config, states: team.states };
}

function saved(deps: Deps, project: string) {
  const found = deps.store.saved(project);
  if (!found) throw new SyncError("not_configured", `set up ${project} first`);
  if (found.config.create.some((rule) => !rule.since) || (found.config.shareNew && !found.config.shareNewSince)) {
    keepCutoffs(found.config, found.config, cutoff(deps));
    deps.store.saveConfig(found.config, found.states);
  }
  return found;
}

export async function projectKey(deps: Deps, project: string): Promise<string> {
  if (!project) throw new SyncError("invalid", "name the project");
  return deps.store.saved(project) ? project : deps.ledger.key(project);
}

async function issueFor(deps: Deps, ref: string): Promise<LinearIssue> {
  const issue = await deps.linear.issue(issueRef(ref));
  if (!issue) throw new SyncError("not_found", `no Linear issue ${ref} for this key`);
  return issue;
}

function checkUnlinked(deps: Deps, project: string, issue: LinearIssue, teamId: string) {
  if (issue.teamId !== teamId) throw new SyncError("invalid", `${issue.identifier} is in another Linear team than this project's`);
  const existing = deps.store.linkOfIssue(project, issue.id);
  if (existing) throw new SyncError("conflict", `${issue.identifier} is already linked to ${existing.item}`);
}

export async function link(deps: Deps, project: string, itemId: string, ref: string): Promise<Link> {
  project = await projectKey(deps, project);
  const { config, states } = saved(deps, project);
  const issue = await issueFor(deps, ref);
  checkUnlinked(deps, project, issue, config.teamId);
  const item = await deps.ledger.item(project, itemId);
  if (!item) throw new SyncError("not_found", `no work item ${itemId} in ${project}`);
  const existing = deps.store.link(project, item.id);
  if (existing) throw new SyncError("conflict", `${item.id} is already linked to ${existing.identifier}`);
  await deps.ledger.work(project, { action: "edit", itemId: item.id, change: { addLabels: [linkLabel(issue.identifier)] } });
  await deps.ledger.work(project, { action: "comment", itemId: item.id, text: `Linked to Linear ${issue.identifier}` });
  const linked: Link = { project, item: item.id, issueId: issue.id, identifier: issue.identifier, url: issue.url, linkedAt: deps.now().toISOString(), lastLedger: "", lastLinear: "", diverged: "", profile: "" };
  deps.store.addLink(linked);
  deps.store.note(project, item.id, `Linked to ${issue.identifier}`);
  const fresh = (await deps.ledger.item(project, item.id))!;
  baseline(deps, linked, fresh, issue);
  await syncLink(deps, config, states, linked, fresh, issue);
  return deps.store.link(project, item.id)!;
}

export async function importIssue(deps: Deps, project: string, ref: string, parent?: string): Promise<Link> {
  project = await projectKey(deps, project);
  const { config, states } = saved(deps, project);
  const issue = await issueFor(deps, ref);
  checkUnlinked(deps, project, issue, config.teamId);
  const profile = profileForIssue(config, issue.labels)?.label;
  const labels = [config.label, linkLabel(issue.identifier), ...(profile ? [profile] : [])];
  const id = await deps.ledger.add(project, { text: issue.title, description: issue.description, labels, parent });
  await deps.ledger.work(project, { action: "comment", itemId: id, text: `Imported from Linear ${issue.identifier}` });
  const linked: Link = { project, item: id, issueId: issue.id, identifier: issue.identifier, url: issue.url, linkedAt: deps.now().toISOString(), lastLedger: "open", lastLinear: "", diverged: "", profile: profile ?? "" };
  deps.store.addLink(linked);
  deps.store.note(project, id, `Imported ${issue.identifier}`);
  const item = (await deps.ledger.item(project, id))!;
  baseline(deps, linked, item, issue);
  await syncLink(deps, config, states, linked, item, issue);
  return deps.store.link(project, id)!;
}

export async function unlink(deps: Deps, project: string, itemId: string): Promise<void> {
  project = await projectKey(deps, project);
  const linked = deps.store.link(project, itemId);
  if (!linked) throw new SyncError("not_found", `${itemId} is not linked`);
  deps.store.removeLink(project, itemId);
  await deps.ledger.work(project, { action: "edit", itemId, change: { removeLabels: [linkLabel(linked.identifier)] } });
  await deps.ledger.work(project, { action: "comment", itemId, text: `Unlinked from Linear ${linked.identifier}` });
  deps.store.note(project, itemId, `Unlinked from ${linked.identifier}`);
}

function stateNamed(states: LinearState[], name: string): LinearState | undefined {
  return states.find((s) => s.name.toLowerCase() === name.toLowerCase());
}

function commentKey(at: string, actor: string, text: string): string {
  return `${at}|${actor}|${crypto.createHash("sha256").update(text).digest("hex").slice(0, 16)}`;
}

export function ledgerRef(item: string): string {
  return `https://agenthail.invalid/ledger/${encodeURIComponent(item)}`;
}

// What was said before the link, or while the item was not shareable, stays
// on its own side.
function keepLedgerComments(deps: Deps, linked: Link, item: Item) {
  for (const entry of item.timeline) {
    if (entry.kind === "comment") deps.store.markSent(linked.project, linked.item, "out", commentKey(entry.at, entry.actor, entry.text));
  }
}

function baseline(deps: Deps, linked: Link, item: Item, issue: LinearIssue) {
  keepLedgerComments(deps, linked, item);
  for (const c of issue.comments) deps.store.markSent(linked.project, linked.item, "in", c.id);
}

async function diverge(deps: Deps, linked: Link, reason: string) {
  if (linked.diverged === reason) return;
  linked.diverged = reason;
  await deps.ledger.work(linked.project, { action: "comment", itemId: linked.item, text: `Linear ${linked.identifier} differs: ${reason}` });
  deps.store.note(linked.project, linked.item, `Differs from ${linked.identifier}: ${reason}`);
}

function canceledState(states: LinearState[]): LinearState | undefined {
  const canceled = states.filter((s) => s.type === "canceled");
  return canceled.find((s) => s.name.toLowerCase() === "canceled") ?? canceled[0];
}

// A deleted item cancels its issue once, and is otherwise left out of the
// sync until it is restored. Nothing is deleted in Linear.
async function syncDeleted(deps: Deps, states: LinearState[], linked: Link, shareable: boolean, linearId: string) {
  if (shareable && linked.lastLedger !== "deleted") {
    const canceled = canceledState(states);
    if (!canceled) {
      await diverge(deps, linked, "the ledger item is deleted, and the Linear team has no canceled state to move the issue to");
    } else {
      if (canceled.id !== linearId) await deps.linear.setState(linked.issueId, canceled.id);
      linearId = canceled.id;
      const id = await deps.linear.comment(linked.issueId, `Agenthail ${linked.item} was deleted, so this issue is canceled. Restoring the item moves it back.`);
      deps.store.markSent(linked.project, linked.item, "out", `deleted|${deps.now().toISOString()}`, id);
      deps.store.note(linked.project, linked.item, `Deleted; ${linked.identifier} moved to ${canceled.name}`);
    }
  }
  linked.lastLedger = "deleted";
  linked.lastLinear = linearId;
  deps.store.updateLink(linked);
}

// issue is null when Linear has not changed it since the last poll.
export async function syncLink(deps: Deps, config: ProjectConfig, states: LinearState[], linked: Link, item: Item, issue: LinearIssue | null): Promise<void> {
  const shareable = item.labels.includes(config.label);
  const mapping = mappingFor(config, item.labels);
  let linearId = issue?.state.id ?? linked.lastLinear;
  const linearName = states.find((s) => s.id === linearId)?.name ?? issue?.state.name ?? "";
  const remapped = mapping.profile !== linked.profile;
  const ledgerMoved = remapped || placeKey(placeOf(item)) !== linked.lastLedger;
  const linearMoved = linearId !== linked.lastLinear;
  const wanted = linearName ? placeFor(mapping, linearName) : undefined;
  if (remapped && linked.lastLedger) deps.store.note(linked.project, linked.item, mapping.profile ? `Maps by the ${mapping.profile} rules` : "Maps by the project's rules");
  let current = item;
  if (item.state === "deleted") return syncDeleted(deps, states, linked, shareable, linearId);

  if (wanted && samePlace(placeOf(item), wanted)) {
    linked.diverged = "";
  } else if (ledgerMoved && (!linearMoved || config.winner === "ledger")) {
    const name = linearFor(mapping, placeOf(item));
    const target = name ? stateNamed(states, name) : undefined;
    if (shareable && target && target.id !== linearId) {
      await deps.linear.setState(linked.issueId, target.id);
      deps.store.note(linked.project, linked.item, `${linked.identifier} moved to ${target.name}`);
      linearId = target.id;
    }
    linked.diverged = "";
  } else if (linearMoved && wanted) {
    const plan = planInbound(item, wanted, linked.identifier, linearName);
    if ("gated" in plan) {
      await diverge(deps, linked, `Linear moved it to ${linearName}; ${plan.gated}`);
    } else {
      try {
        for (const step of plan.steps) await deps.ledger.work(linked.project, { ...step, itemId: linked.item });
        linked.diverged = "";
        deps.store.note(linked.project, linked.item, `Followed ${linked.identifier} to ${linearName}`);
      } catch (error: any) {
        await diverge(deps, linked, `Linear moved it to ${linearName}; the ledger refused: ${error?.message ?? error}`);
      }
      current = (await deps.ledger.item(linked.project, linked.item)) ?? item;
    }
  }

  if (issue) {
    const ours = deps.store.sentLinearIds(linked.project, linked.item);
    for (const c of issue.comments) {
      if (ours.has(c.id) || deps.store.wasSent(linked.project, linked.item, "in", c.id)) continue;
      await deps.ledger.work(linked.project, { action: "comment", itemId: linked.item, text: clip(`${c.author} on Linear ${linked.identifier}: ${c.body}`) });
      deps.store.markSent(linked.project, linked.item, "in", c.id);
    }
  }
  if (!shareable) keepLedgerComments(deps, linked, current);
  if (shareable) {
    if (!deps.store.wasSent(linked.project, linked.item, "ref", "ledger")) {
      await deps.linear.attach(linked.issueId, ledgerRef(linked.item), `Agenthail ${linked.item}`);
      deps.store.markSent(linked.project, linked.item, "ref", "ledger");
    }
    for (const entry of current.timeline) {
      if (entry.actor === deps.actor) continue;
      if (entry.kind === "comment") {
        const key = commentKey(entry.at, entry.actor, entry.text);
        if (deps.store.wasSent(linked.project, linked.item, "out", key)) continue;
        const id = await deps.linear.comment(linked.issueId, entry.text);
        deps.store.markSent(linked.project, linked.item, "out", key, id);
      }
      const pr = entry.kind === "log" ? entry.text.match(PR_LINE) : null;
      if (pr && !deps.store.wasSent(linked.project, linked.item, "pr", pr[1])) {
        await deps.linear.attach(linked.issueId, pr[1], "Pull request");
        deps.store.markSent(linked.project, linked.item, "pr", pr[1]);
      }
    }
  }
  linked.lastLedger = placeKey(placeOf(current));
  linked.lastLinear = linearId;
  linked.profile = mapping.profile;
  deps.store.updateLink(linked);
}

// The ledger records when an item was added to the whole second, so a cutoff
// starts at the start of the next second: an item added in the same second as
// the cutoff counts as already there.
function cutoff(deps: Deps): string {
  return new Date((Math.floor(deps.now().getTime() / 1000) + 1) * 1000).toISOString();
}

export function addedSince(item: Item, since: string | undefined): boolean {
  return !!since && Date.parse(item.createdAt) >= Date.parse(since);
}

// An issue is created under an id chosen and kept first, and the item is
// linked before anything else happens, so a run cut short anywhere is picked
// up by the next one without a second issue.
async function createFor(deps: Deps, config: ProjectConfig, states: LinearState[], item: Item, rule: CreateRule): Promise<LinearIssue> {
  const pending = deps.store.pendingIssue(config.project, item.id);
  let issue = pending ? await deps.linear.issueById(pending) : null;
  if (!issue) {
    const id = pending ?? crypto.randomUUID();
    if (!pending) deps.store.markSent(config.project, item.id, "create", id);
    issue = await deps.linear.create({ id, teamId: rule.teamId || config.teamId, ...(rule.projectId ? { projectId: rule.projectId } : {}), title: item.text, description: item.description });
  }
  if (!item.labels.includes(linkLabel(issue.identifier))) await deps.ledger.work(config.project, { action: "edit", itemId: item.id, change: { addLabels: [linkLabel(issue.identifier)] } });
  const linked: Link = { project: config.project, item: item.id, issueId: issue.id, identifier: issue.identifier, url: issue.url, linkedAt: deps.now().toISOString(), lastLedger: "", lastLinear: issue.state.id, diverged: "", profile: "" };
  deps.store.addLink(linked);
  await deps.ledger.work(config.project, { action: "comment", itemId: item.id, text: `Created Linear ${issue.identifier}` });
  deps.store.note(config.project, item.id, `Created ${issue.identifier}`);
  const fresh = (await deps.ledger.item(config.project, item.id)) ?? item;
  baseline(deps, linked, fresh, issue);
  await syncLink(deps, config, states, linked, fresh, issue);
  return issue;
}

// A shareable, unsettled item a create rule covers that has no issue yet: not
// linked, and labelled linear:<id> only by a create cut short.
function wantsIssue(deps: Deps, config: ProjectConfig, item: Item): CreateRule | undefined {
  if (SETTLED.has(item.state) || !item.labels.includes(config.label) || deps.store.link(config.project, item.id)) return undefined;
  if (item.labels.some((l) => l.startsWith("linear:")) && !deps.store.pendingIssue(config.project, item.id)) return undefined;
  return createRuleFor(config, item.parent);
}

export type Backfilled = { item: string; text: string; feature: string; projectId?: string; identifier?: string };

// An action answers within 30 seconds, so a backfill starts no new item after
// this long and says how many are left.
const BACKFILL_MS = 20 * 1000;

// Creates an issue for each existing item a create rule covers, one at a time,
// or with dryRun lists them. It is never run by itself.
export async function backfill(deps: Deps, project: string, dryRun: boolean): Promise<{ project: string; dryRun: boolean; items: Backfilled[]; remaining?: number; error?: string }> {
  project = await projectKey(deps, project);
  const { config, states } = saved(deps, project);
  const items: Backfilled[] = [];
  for (const item of await deps.ledger.items(project)) {
    const rule = wantsIssue(deps, config, item);
    if (rule) items.push({ item: item.id, text: item.text, feature: rule.feature, ...(rule.projectId ? { projectId: rule.projectId } : {}) });
  }
  if (dryRun) return { project, dryRun, items };
  const done: Backfilled[] = [];
  const started = deps.now().getTime();
  for (const [n, entry] of items.entries()) {
    if (deps.now().getTime() - started >= BACKFILL_MS) return { project, dryRun, items: done, remaining: items.length - n };
    const item = await deps.ledger.item(project, entry.item);
    const rule = item && wantsIssue(deps, config, item);
    if (!rule) continue;
    try {
      done.push({ ...entry, identifier: (await createFor(deps, config, states, item, rule)).identifier });
    } catch (error: any) {
      return { project, dryRun, items: done, error: `${entry.item}: ${error?.message ?? error}` };
    }
  }
  return { project, dryRun, items: done };
}

export type ProjectResult = { project: string; checked: number; error?: string };

type Gone = "trashed" | "deleted";

const GONE_REASON: Record<Gone, string> = {
  trashed: "the Linear issue is gone: it is in Linear's trash, and restoring it there resumes the sync",
  deleted: "the Linear issue is gone: deleted, or out of this key's reach",
};

function goneFrom(presence: Map<string, Presence>, issueId: string): Gone | undefined {
  const found = presence.get(issueId);
  if (!found) return "deleted";
  return found.trashed ? "trashed" : undefined;
}

async function markGone(deps: Deps, linked: Link, why: Gone) {
  await diverge(deps, linked, GONE_REASON[why]);
  deps.store.setGone(linked.project, linked.item, true);
  deps.store.setRefetch(linked.project, linked.item, false);
  deps.store.updateLink(linked);
}

async function markBack(deps: Deps, linked: Link) {
  await deps.ledger.work(linked.project, { action: "comment", itemId: linked.item, text: `Linear ${linked.identifier} is back; syncing again` });
  deps.store.setGone(linked.project, linked.item, false);
  linked.diverged = "";
  deps.store.updateLink(linked);
  deps.store.note(linked.project, linked.item, `${linked.identifier} is back in Linear`);
}

// Without poll, Linear is taken as unchanged since the last poll: a ledger
// change sends what moved there without asking Linear for anything.
//
// The cursor covers only what a poll read from Linear. A link that fails after
// its issue was read is read again by the next poll, so one link's failure
// never holds the cursor for the others.
export async function syncProject(deps: Deps, project: string, options: { poll: boolean; signal?: AbortSignal }): Promise<ProjectResult> {
  const { config, states } = saved(deps, project);
  const started = deps.now();
  const links = deps.store.links(project);
  const gone = deps.store.gone(project);
  const refetch = deps.store.refetch(project);
  const since = deps.store.since(project) ?? links.reduce((oldest, l) => (l.linkedAt < oldest ? l.linkedAt : oldest), started.toISOString());
  const missing = new Map<string, Gone>();
  const updated = new Map<string, LinearIssue>();
  if (options.poll && links.length) {
    const presence = await deps.linear.presence(links.map((l) => l.issueId), options.signal);
    const read: string[] = [];
    for (const l of links) {
      const why = goneFrom(presence, l.issueId);
      if (why) missing.set(l.issueId, why);
      else if (gone.has(l.item) || refetch.has(l.item) || Date.parse(presence.get(l.issueId)!.updatedAt) > Date.parse(since)) read.push(l.issueId);
    }
    for (const issue of read.length ? await deps.linear.issues(read, options.signal) : []) updated.set(issue.id, issue);
  }
  const items = new Map((await deps.ledger.items(project)).map((item) => [item.id, item]));
  let failure = "";
  if (config.shareNew) {
    for (const item of items.values()) {
      if (item.state === "deleted" || !addedSince(item, config.shareNewSince) || deps.store.wasShared(project, item.id)) continue;
      if (item.labels.includes(config.label)) {
        deps.store.markShared(project, item.id);
        continue;
      }
      try {
        await deps.ledger.work(project, { action: "edit", itemId: item.id, change: { addLabels: [config.label] } });
        item.labels.push(config.label);
        deps.store.markShared(project, item.id);
        deps.store.note(project, item.id, SHARED_NOTE);
      } catch (error: any) {
        failure ||= `${item.id}: ${error?.message ?? error}`;
      }
    }
  }
  for (const linked of links) {
    const item = items.get(linked.item);
    const issue = updated.get(linked.issueId) ?? null;
    try {
      if (!item) {
        await diverge(deps, linked, "the ledger item is gone");
        deps.store.updateLink(linked);
        continue;
      }
      const why = missing.get(linked.issueId);
      if (why) {
        await markGone(deps, linked, why);
        continue;
      }
      if (gone.has(linked.item)) {
        if (!issue) continue;
        await markBack(deps, linked);
      }
      await syncLink(deps, config, states, linked, item, issue);
      if (issue) deps.store.setRefetch(project, linked.item, false);
    } catch (error: any) {
      if (error?.code === "gone") {
        try {
          const why = goneFrom(await deps.linear.presence([linked.issueId], options.signal), linked.issueId);
          if (why) {
            await markGone(deps, linked, why);
            continue;
          }
        } catch (confirm: any) {
          error = confirm;
        }
      }
      if (issue) deps.store.setRefetch(project, linked.item, true);
      failure ||= `${linked.item} (${linked.identifier}): ${error?.message ?? error}`;
    }
  }
  for (const item of items.values()) {
    const rule = wantsIssue(deps, config, item);
    if (!rule || !addedSince(item, rule.since)) continue;
    try {
      await createFor(deps, config, states, item, rule);
    } catch (error: any) {
      failure ||= `${item.id}: ${error?.message ?? error}`;
    }
  }
  if (options.poll) deps.store.setSince(project, new Date(started.getTime() - POLL_OVERLAP_MS).toISOString());
  return failure ? { project, checked: links.length, error: failure } : { project, checked: links.length };
}
