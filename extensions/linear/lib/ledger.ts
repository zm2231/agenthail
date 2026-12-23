import type { LedgerState, Place } from "./config.ts";

const PAGE = 25;
const OVERSIZE = /result exceeds \d+ bytes/;

export type Call = (tool: string, args: Record<string, unknown>) => Promise<any>;

export type Entry = { at: string; actor: string; kind: string; text: string };

export type Item = {
  id: string;
  text: string;
  description: string;
  state: LedgerState | "deleted";
  phase: string;
  assignee: string;
  clauseId: string;
  parent: string;
  labels: string[];
  timeline: Entry[];
  createdAt: string;
};

function itemOf(raw: any): Item {
  return {
    id: raw.id,
    text: raw.text ?? "",
    description: raw.description ?? "",
    state: raw.state,
    phase: raw.phase ?? "",
    assignee: raw.assignee ?? "",
    clauseId: raw.clauseId ?? "",
    parent: raw.parent ?? "",
    labels: raw.labels ?? [],
    timeline: (raw.timeline ?? []).map((e: any) => ({ at: e.at, actor: e.actor ?? "", kind: e.kind ?? "", text: e.text ?? "" })),
    createdAt: raw.createdAt ?? "",
  };
}

export function placeOf(item: Item): Place {
  return item.phase ? { state: item.state as LedgerState, phase: item.phase } : { state: item.state as LedgerState };
}

type Kept = { version: string; items: Map<string, Item> };

export class Ledger {
  private call: Call;
  private kept = new Map<string, Kept>();

  constructor(call: Call) {
    this.call = call;
  }

  async key(project: string): Promise<string> {
    const board = await this.call("agenthail_ledger_read", { project, view: "board" });
    return board.projectKey;
  }

  async item(project: string, id: string): Promise<Item | null> {
    try {
      const view = await this.call("agenthail_ledger_read", { project, view: "item", id });
      return view.kind === "work" && view.item?.item ? itemOf(view.item.item) : null;
    } catch (error: any) {
      if (error?.code === "not_found") return null;
      throw error;
    }
  }

  async items(project: string): Promise<Item[]> {
    const kept = this.kept.get(project);
    const now = (kept && (await this.read(project, kept))) ?? (await this.read(project))!;
    this.kept.set(project, now);
    return [...now.items.values()];
  }

  forget(project: string) {
    this.kept.delete(project);
  }

  // A tool result is capped in bytes, and items vary in size, so a page that
  // does not fit is asked for again at half the limit. The version kept is the
  // first page's: a change made to an item already read, while later pages are
  // read, comes after it and is read next time.
  private async read(project: string, from?: Kept): Promise<Kept | null> {
    const items = new Map(from?.items);
    let version: string | undefined;
    let cursor = "";
    let limit = PAGE;
    for (;;) {
      let view: any;
      try {
        view = await this.call("agenthail_ledger_read", { project, view: "work", limit, ...(from ? { since: from.version } : {}), ...(cursor ? { cursor } : {}) });
      } catch (error: any) {
        if (!OVERSIZE.test(error?.message ?? "")) throw error;
        if (limit === 1) throw new Error(`the ${from ? "next changed" : "next"} ledger item ${cursor ? `after ${cursor} ` : ""}in ${project} does not fit in one read: ${error.message}`);
        limit = Math.max(1, Math.floor(limit / 2));
        continue;
      }
      if (from && !view.partial) return null;
      version ??= view.version;
      for (const id of view.removed ?? []) items.delete(id);
      for (const raw of view.work ?? []) items.set(raw.id, itemOf(raw));
      if (!view.nextCursor || view.nextCursor === cursor) return { version: version!, items };
      cursor = view.nextCursor;
    }
  }

  work(project: string, request: Record<string, unknown>): Promise<any> {
    return this.call("agenthail_ledger_write", { project, op: "work", request });
  }

  async add(project: string, fields: { text: string; description: string; labels: string[]; parent?: string }): Promise<string> {
    const added = await this.work(project, {
      action: "add",
      text: fields.text,
      fields: { type: "task", priority: "P2", labels: fields.labels, ...(fields.description ? { description: fields.description } : {}), ...(fields.parent ? { parent: fields.parent } : {}) },
    });
    return added.item.id;
  }
}
