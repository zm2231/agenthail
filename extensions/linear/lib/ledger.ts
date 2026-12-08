import type { LedgerState, Place } from "./config.ts";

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
  };
}

export function placeOf(item: Item): Place {
  return item.phase ? { state: item.state as LedgerState, phase: item.phase } : { state: item.state as LedgerState };
}

export class Ledger {
  private call: Call;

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
    const items: Item[] = [];
    let cursor = "";
    for (let page = 0; page < 200; page++) {
      const view = await this.call("agenthail_ledger_read", { project, view: "work", limit: 100, ...(cursor ? { cursor } : {}) });
      items.push(...(view.work ?? []).map(itemOf));
      if (!view.nextCursor) break;
      cursor = view.nextCursor;
    }
    return items;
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
