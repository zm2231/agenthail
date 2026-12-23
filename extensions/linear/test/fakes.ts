import { DatabaseSync } from "node:sqlite";
import { Ledger } from "../lib/ledger.ts";
import { Linear } from "../lib/linear.ts";
import { Store } from "../lib/store.ts";
import type { Deps } from "../lib/sync.ts";

export const TEAM = { id: "team-1", key: "ACME" };

export const STATES: { id: string; name: string; type: string }[] = [
  { id: "s-backlog", name: "Backlog", type: "backlog" },
  { id: "s-bugreview", name: "Bug Review", type: "unstarted" },
  { id: "s-todo", name: "Todo", type: "unstarted" },
  { id: "s-ready", name: "Ready", type: "unstarted" },
  { id: "s-progress", name: "In Progress", type: "started" },
  { id: "s-waiting", name: "Waiting", type: "started" },
  { id: "s-review", name: "In Review", type: "started" },
  { id: "s-qa", name: "Ready for QA", type: "started" },
  { id: "s-done", name: "Done", type: "completed" },
  { id: "s-canceled", name: "Canceled", type: "canceled" },
  { id: "s-duplicate", name: "Duplicate", type: "canceled" },
];

type FakeIssue = {
  id: string;
  identifier: string;
  title: string;
  description: string;
  stateId: string;
  updatedAt: string;
  comments: { id: string; body: string; createdAt: string; user: { name: string } }[];
  attachments: { url: string; title: string }[];
  labels: string[];
  trashed?: boolean;
  archived?: boolean;
  created?: { teamId: string; projectId?: string };
};

export class FakeLinear {
  issues = new Map<string, FakeIssue>();
  calls: string[] = [];
  bodies: string[] = [];
  key = "lin_api_fixture";
  clock: () => Date;
  private next = 1;

  constructor(clock: () => Date) {
    this.clock = clock;
  }

  // Set to make the next create succeed in Linear while its answer is lost.
  loseNextCreate = false;
  onCreate = () => {};

  add(title: string, stateName = "Todo", id?: string): FakeIssue {
    const n = this.next++;
    const issue: FakeIssue = { id: id ?? `issue-${n}`, identifier: `${TEAM.key}-${n}`, title, description: `About ${title}`, stateId: STATES.find((s) => s.name === stateName)!.id, updatedAt: this.clock().toISOString(), comments: [], attachments: [], labels: [] };
    this.issues.set(issue.id, issue);
    return issue;
  }

  move(issue: FakeIssue, stateName: string) {
    issue.stateId = STATES.find((s) => s.name === stateName)!.id;
    issue.updatedAt = this.clock().toISOString();
  }

  say(issue: FakeIssue, name: string, body: string) {
    issue.comments.push({ id: `c-${this.next++}`, body, createdAt: this.clock().toISOString(), user: { name } });
    issue.updatedAt = this.clock().toISOString();
  }

  trash(issue: FakeIssue) {
    issue.trashed = true;
    issue.updatedAt = this.clock().toISOString();
  }

  restore(issue: FakeIssue) {
    issue.trashed = false;
    issue.updatedAt = this.clock().toISOString();
  }

  // Archived, as Linear does by itself to issues long closed.
  archive(issue: FakeIssue) {
    issue.archived = true;
    issue.updatedAt = this.clock().toISOString();
  }

  remove(issue: FakeIssue) {
    this.issues.delete(issue.id);
  }

  states = STATES.slice();

  dropState(name: string) {
    this.states = this.states.filter((s) => s.name !== name);
  }

  stateOf(issue: FakeIssue): string {
    return STATES.find((s) => s.id === issue.stateId)!.name;
  }

  writes(): string[] {
    return this.calls.filter((c) => !["LinearTeams", "LinearTeam", "LinearIssue", "LinearPresence", "LinearIssues"].includes(c));
  }

  private view(issue: FakeIssue) {
    return {
      id: issue.id, identifier: issue.identifier, title: issue.title, description: issue.description, url: `https://linear.app/acme/issue/${issue.identifier}/x`,
      updatedAt: issue.updatedAt, team: { id: TEAM.id }, state: STATES.find((s) => s.id === issue.stateId),
      labels: { nodes: issue.labels.map((name) => ({ name })) },
      comments: this.commentPage(issue, 0),
    };
  }

  commentPage(issue: FakeIssue, start: number) {
    const end = start + 100;
    return { nodes: issue.comments.slice(start, end), pageInfo: { hasNextPage: issue.comments.length > end, endCursor: String(end) } };
  }

  private find(ref: string): FakeIssue | undefined {
    return this.issues.get(ref) ?? [...this.issues.values()].find((i) => i.identifier === ref);
  }

  private live(ref: string): FakeIssue | undefined {
    const issue = this.find(ref);
    return issue && !issue.trashed ? issue : undefined;
  }

  fetch = async (path: string, init: any) => {
    if (path !== "/graphql" || init.method !== "POST") throw new Error(`unexpected ${init.method} ${path}`);
    const { operationName: op, variables: v } = init.body;
    this.calls.push(op);
    this.bodies.push(JSON.stringify(init.body));
    const ok = (data: unknown) => ({ status: 200, ok: true, json: () => ({ data }), text: () => "" });
    const notFound = { status: 200, ok: true, json: () => ({ data: null, errors: [{ message: "Entity not found: Issue", extensions: { type: "invalid input", userPresentableMessage: "Could not find referenced Issue." } }] }), text: () => "" };
    const archivedToo = /includeArchived: true/.test(init.body.query);
    const listed = () => [...this.issues.values()].filter((i) => v.ids.includes(i.id) && (archivedToo || !(i.archived || i.trashed)));
    const team = { id: TEAM.id, key: TEAM.key, states: { nodes: this.states } };
    switch (op) {
      case "LinearTeams":
        return ok({ teams: { nodes: v.key === TEAM.key ? [team] : [] } });
      case "LinearTeam":
        return ok({ team: v.id === TEAM.id ? team : null });
      case "LinearIssue": {
        const issue = this.find(v.id);
        return issue ? ok({ issue: this.view(issue) }) : notFound;
      }
      case "LinearPresence":
        return ok({ issues: { nodes: listed().map((i) => ({ id: i.id, trashed: i.trashed ? true : null, updatedAt: i.updatedAt })), pageInfo: { hasNextPage: false } } });
      case "LinearIssues":
        return ok({ issues: { nodes: listed().map((i) => this.view(i)), pageInfo: { hasNextPage: false } } });
      case "LinearComments": {
        const issue = this.find(v.id)!;
        const start = Number(v.after);
        return ok({ issue: { comments: this.commentPage(issue, start) } });
      }
      case "LinearSetState": {
        const issue = this.live(v.id);
        if (!issue) return notFound;
        issue.stateId = v.state;
        issue.updatedAt = this.clock().toISOString();
        return ok({ issueUpdate: { success: true } });
      }
      case "LinearComment": {
        const issue = this.live(v.issue);
        if (!issue) return notFound;
        const comment = { id: `c-${this.next++}`, body: v.body, createdAt: this.clock().toISOString(), user: { name: "Agenthail bot" } };
        issue.comments.push(comment);
        issue.updatedAt = comment.createdAt;
        return ok({ commentCreate: { success: true, comment: { id: comment.id } } });
      }
      case "LinearAttach": {
        const issue = this.live(v.issue);
        if (!issue) return notFound;
        issue.attachments = issue.attachments.filter((a) => a.url !== v.url).concat({ url: v.url, title: v.title });
        return ok({ attachmentCreate: { success: true } });
      }
      case "LinearCreate": {
        this.onCreate();
        if (this.issues.has(v.input.id)) return { status: 200, ok: true, json: () => ({ errors: [{ message: "id already exists" }] }), text: () => "" };
        const issue = this.add(v.input.title, "Backlog", v.input.id);
        issue.description = v.input.description;
        issue.created = { teamId: v.input.teamId, ...(v.input.projectId ? { projectId: v.input.projectId } : {}) };
        if (this.loseNextCreate) {
          this.loseNextCreate = false;
          return { status: 502, ok: false, json: () => ({}), text: () => "" };
        }
        return ok({ issueCreate: { success: true, issue: this.view(issue) } });
      }
    }
    throw new Error(`unknown operation ${op}`);
  };
}

type FakeItem = {
  id: string; text: string; description: string; state: string; phase: string; assignee: string; clauseId: string; parent: string; labels: string[];
  timeline: { at: string; actor: string; kind: string; text: string }[];
  createdAt: string;
};

const TRANSITIONS: Record<string, { from: string[]; to: string }> = {
  block: { from: ["open", "in_progress"], to: "blocked" },
  unblock: { from: ["blocked"], to: "open" },
  reopen: { from: ["done", "closed"], to: "open" },
  close: { from: ["open", "in_progress", "blocked", "in_review", "parked"], to: "closed" },
  park: { from: ["open", "in_progress", "blocked", "parked"], to: "parked" },
  unpark: { from: ["parked"], to: "open" },
};

const EXTENSION_ACTIONS = ["add", "comment", "edit", "block", "unblock", "park", "unpark", "close", "reopen"];

function refusal(code: string, message: string) {
  return Object.assign(new Error(message), { code });
}

export class FakeLedger {
  key = "repo:example.com/acme/widgets";
  name = "widgets";
  items = new Map<string, FakeItem>();
  writes: Record<string, any>[] = [];
  reads: number[] = [];
  outputLimit = 16384;
  // Set to refuse the next write it matches, once.
  refuseNext: ((req: any) => boolean) | null = null;
  clock: () => Date;
  private next = 1;

  constructor(clock: () => Date) {
    this.clock = clock;
  }

  add(text: string, fields: Partial<FakeItem> = {}): FakeItem {
    const item: FakeItem = { id: `W${this.next++}`, text, description: "", state: "open", phase: "", assignee: "", clauseId: "", parent: "", labels: [], timeline: [], createdAt: this.clock().toISOString(), ...fields };
    this.items.set(item.id, item);
    return item;
  }

  note(item: FakeItem, actor: string, kind: string, text: string) {
    item.timeline.push({ at: this.clock().toISOString().replace("Z", "000000Z"), actor, kind, text });
  }

  notes(item: FakeItem): string[] {
    return item.timeline.filter((e) => e.kind === "comment" && e.actor === "extension:linear").map((e) => e.text);
  }

  beforeRead: ((args: any) => void) | null = null;
  private feed = "feed1";
  private revision = 0;
  private served = new Map<string, { raw: string; revision: number }>();
  private removed = new Map<string, number>();

  // As when the daemon starts again: no version it gave before is known.
  restart() {
    this.feed = `feed${Number(this.feed.slice(4)) + 1}`;
    this.revision = 0;
    this.served.clear();
    this.removed.clear();
  }

  private refresh() {
    const next = this.revision + 1;
    for (const [id, item] of this.items) {
      const raw = JSON.stringify(item);
      if (this.served.get(id)?.raw === raw) continue;
      this.served.set(id, { raw, revision: next });
      this.removed.delete(id);
      this.revision = next;
    }
    for (const id of [...this.served.keys()]) {
      if (this.items.has(id)) continue;
      this.served.delete(id);
      this.removed.set(id, next);
      this.revision = next;
    }
  }

  private project(selector: unknown): void {
    if (selector !== this.key && selector !== this.name) throw refusal("capability_missing", `not granted ${selector}`);
  }

  call = async (tool: string, args: any): Promise<any> => {
    this.project(args.project);
    if (tool === "agenthail_ledger_read") {
      if (args.view === "board") return { projectKey: this.key };
      if (args.view === "item") {
        const item = this.items.get(args.id);
        if (!item) throw refusal("not_found", `no ${args.id}`);
        return { kind: "work", item: { item: structuredClone(item) } };
      }
      if (args.view === "work") {
        this.beforeRead?.(args);
        this.refresh();
        const [feed, revision] = String(args.since ?? "").split(".");
        const partial = feed === this.feed && Number(revision) <= this.revision;
        const after = partial ? Number(revision) : 0;
        const number = (id: string) => Number(id.slice(1));
        const all = [...this.served].filter(([, row]) => row.revision > after).sort(([a], [b]) => number(a) - number(b));
        const rest = all.filter(([id]) => !args.cursor || number(id) > number(args.cursor));
        const page = rest.slice(0, args.limit ?? 25);
        const result: any = { work: page.map(([, row]) => JSON.parse(row.raw)), version: `${this.feed}.${this.revision}` };
        if (args.since) result.partial = partial;
        const removed = [...this.removed].filter(([, at]) => at > after).map(([id]) => id);
        if (partial && !args.cursor && removed.length) result.removed = removed;
        if (page.length < rest.length) result.nextCursor = page[page.length - 1][0];
        this.reads.push(args.limit);
        if (JSON.stringify(result).length > this.outputLimit) throw refusal("invalid", `The result exceeds ${this.outputLimit} bytes; ask for a smaller limit.`);
        return result;
      }
    }
    if (tool !== "agenthail_ledger_write" || args.op !== "work") throw refusal("invalid", `unexpected ${tool}`);
    const req = args.request;
    if (!EXTENSION_ACTIONS.includes(req.action)) throw refusal("capability_missing", `${req.action} is not for extensions`);
    if (this.refuseNext?.(req)) {
      this.refuseNext = null;
      throw refusal("unavailable", "the ledger is busy");
    }
    this.writes.push(req);
    const actor = "extension:linear";
    if (req.action === "add") {
      const item = this.add(req.text, { description: req.fields?.description ?? "", labels: req.fields?.labels ?? [], parent: req.fields?.parent ?? "" });
      this.note(item, actor, "created", req.text);
      return { item: { id: item.id } };
    }
    const item = this.items.get(req.itemId);
    if (!item) throw refusal("invalid", `${req.itemId} is not a work item`);
    if (req.action === "comment") {
      this.note(item, actor, req.action, req.text);
      return { item };
    }
    if (req.action === "edit") {
      for (const l of req.change.addLabels ?? []) if (!item.labels.includes(l)) item.labels.push(l.toLowerCase());
      item.labels = item.labels.filter((l) => !(req.change.removeLabels ?? []).includes(l));
      return { item };
    }
    const t = TRANSITIONS[req.action];
    if (!t.from.includes(item.state)) throw refusal("invalid", `${item.id} is ${item.state}; ${req.action} needs it ${t.from.join(" or ")}`);
    if (req.action === "park" && item.state === "in_progress") throw refusal("invalid", "only its assignee parks it");
    let to = t.to;
    if (req.action === "close" && req.reason.startsWith("done:")) {
      if (item.assignee || item.state === "in_review") throw refusal("invalid", "claimed work is finished through submit and review");
      to = "done";
    }
    if (req.action === "block" && !req.reason) throw refusal("invalid", "block needs a reason");
    item.state = to;
    if (["close", "reopen", "park"].includes(req.action) || (req.action === "block" && item.state === "open")) item.assignee = "";
    this.note(item, actor, "state", req.reason ?? "");
    return { item };
  };
}

export class Clock {
  t = Date.parse("2026-03-02T10:00:00Z");
  now = () => new Date(this.t);
  tick(seconds = 61) {
    this.t += seconds * 1000;
  }
}

export function setup() {
  const clock = new Clock();
  const linear = new FakeLinear(clock.now);
  const ledger = new FakeLedger(clock.now);
  const store = new Store(new DatabaseSync(":memory:"), (name: string) => `linear_${name}`);
  const deps: Deps = { ledger: new Ledger(ledger.call), linear: new Linear(linear.fetch), store, actor: "extension:linear", now: clock.now };
  return { clock, linear, ledger, store, deps };
}
