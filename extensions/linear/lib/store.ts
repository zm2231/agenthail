import type { ProjectConfig } from "./config.ts";
import type { LinearState } from "./linear.ts";

export type Link = {
  project: string;
  item: string;
  issueId: string;
  identifier: string;
  url: string;
  linkedAt: string;
  lastLedger: string;
  lastLinear: string;
  diverged: string;
  profile: string;
};

export type Saved = { config: ProjectConfig; states: LinearState[] };

export type Activity = { at: string; project: string; item: string; text: string };

const KEEP_ACTIVITY = 200;

export const SHARED_NOTE = "Shared as a new item";

export class Store {
  private db: any;
  private t: Record<string, string>;

  constructor(db: any, table: (name: string) => string) {
    this.db = db;
    this.t = { config: table("config"), links: table("links"), sent: table("sent"), cursor: table("cursor"), activity: table("activity"), shared: table("shared"), gone: table("gone"), refetch: table("refetch") };
    db.exec(`CREATE TABLE IF NOT EXISTS ${this.t.config} (project TEXT PRIMARY KEY, config TEXT NOT NULL, states TEXT NOT NULL)`);
    db.exec(`CREATE TABLE IF NOT EXISTS ${this.t.links} (project TEXT NOT NULL, item TEXT NOT NULL, issue_id TEXT NOT NULL, identifier TEXT NOT NULL, url TEXT NOT NULL,
      linked_at TEXT NOT NULL, last_ledger TEXT NOT NULL DEFAULT '', last_linear TEXT NOT NULL DEFAULT '', diverged TEXT NOT NULL DEFAULT '', profile TEXT NOT NULL DEFAULT '',
      PRIMARY KEY (project, item), UNIQUE (project, issue_id))`);
    db.exec(`CREATE TABLE IF NOT EXISTS ${this.t.sent} (project TEXT NOT NULL, item TEXT NOT NULL, kind TEXT NOT NULL, key TEXT NOT NULL, linear_id TEXT NOT NULL DEFAULT '',
      PRIMARY KEY (project, item, kind, key))`);
    db.exec(`CREATE TABLE IF NOT EXISTS ${this.t.cursor} (project TEXT PRIMARY KEY, since TEXT NOT NULL)`);
    db.exec(`CREATE TABLE IF NOT EXISTS ${this.t.activity} (at TEXT NOT NULL, project TEXT NOT NULL, item TEXT NOT NULL, text TEXT NOT NULL)`);
    db.exec(`CREATE TABLE IF NOT EXISTS ${this.t.shared} (project TEXT NOT NULL, item TEXT NOT NULL, PRIMARY KEY (project, item))`);
    db.exec(`CREATE TABLE IF NOT EXISTS ${this.t.gone} (project TEXT NOT NULL, item TEXT NOT NULL, PRIMARY KEY (project, item))`);
    db.exec(`CREATE TABLE IF NOT EXISTS ${this.t.refetch} (project TEXT NOT NULL, item TEXT NOT NULL, PRIMARY KEY (project, item))`);
    db.exec(`INSERT OR IGNORE INTO ${this.t.shared} (project, item) SELECT DISTINCT project, item FROM ${this.t.activity} WHERE text = '${SHARED_NOTE}'`);
  }

  configs(): Saved[] {
    return this.db.prepare(`SELECT config, states FROM ${this.t.config} ORDER BY project`).all().map((row: any) => ({ config: JSON.parse(row.config), states: JSON.parse(row.states) }));
  }

  saved(project: string): Saved | undefined {
    const row = this.db.prepare(`SELECT config, states FROM ${this.t.config} WHERE project = ?`).get(project);
    return row ? { config: JSON.parse(row.config), states: JSON.parse(row.states) } : undefined;
  }

  saveConfig(config: ProjectConfig, states: LinearState[]): void {
    this.db.prepare(`INSERT INTO ${this.t.config} (project, config, states) VALUES (?, ?, ?) ON CONFLICT (project) DO UPDATE SET config = excluded.config, states = excluded.states`)
      .run(config.project, JSON.stringify(config), JSON.stringify(states));
  }

  removeConfig(project: string): void {
    for (const table of [this.t.config, this.t.links, this.t.sent, this.t.cursor, this.t.activity, this.t.shared, this.t.gone, this.t.refetch]) {
      this.db.prepare(`DELETE FROM ${table} WHERE project = ?`).run(project);
    }
  }

  links(project: string): Link[] {
    return this.db.prepare(`SELECT * FROM ${this.t.links} WHERE project = ? ORDER BY item`).all(project).map(linkOf);
  }

  link(project: string, item: string): Link | undefined {
    const row = this.db.prepare(`SELECT * FROM ${this.t.links} WHERE project = ? AND item = ?`).get(project, item);
    return row ? linkOf(row) : undefined;
  }

  linkOfIssue(project: string, issueId: string): Link | undefined {
    const row = this.db.prepare(`SELECT * FROM ${this.t.links} WHERE project = ? AND issue_id = ?`).get(project, issueId);
    return row ? linkOf(row) : undefined;
  }

  addLink(link: Link): void {
    this.db.prepare(`INSERT INTO ${this.t.links} (project, item, issue_id, identifier, url, linked_at, last_ledger, last_linear, diverged, profile) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`)
      .run(link.project, link.item, link.issueId, link.identifier, link.url, link.linkedAt, link.lastLedger, link.lastLinear, link.diverged, link.profile);
  }

  updateLink(link: Link): void {
    this.db.prepare(`UPDATE ${this.t.links} SET last_ledger = ?, last_linear = ?, diverged = ?, profile = ? WHERE project = ? AND item = ?`)
      .run(link.lastLedger, link.lastLinear, link.diverged, link.profile, link.project, link.item);
  }

  removeLink(project: string, item: string): void {
    this.db.prepare(`DELETE FROM ${this.t.links} WHERE project = ? AND item = ?`).run(project, item);
    for (const table of [this.t.sent, this.t.gone, this.t.refetch]) this.db.prepare(`DELETE FROM ${table} WHERE project = ? AND item = ?`).run(project, item);
  }

  // Linked items whose Linear issue was deleted, trashed or put out of the
  // key's reach. The sync leaves them alone until the issue is back.
  gone(project: string): Set<string> {
    return this.items(this.t.gone, project);
  }

  setGone(project: string, item: string, gone: boolean): void {
    this.flag(this.t.gone, project, item, gone);
  }

  // Linked items whose sync failed after their issue was read, so the next
  // poll reads it again whether or not Linear changed it.
  refetch(project: string): Set<string> {
    return this.items(this.t.refetch, project);
  }

  setRefetch(project: string, item: string, refetch: boolean): void {
    this.flag(this.t.refetch, project, item, refetch);
  }

  private items(table: string, project: string): Set<string> {
    return new Set(this.db.prepare(`SELECT item FROM ${table} WHERE project = ?`).all(project).map((row: any) => row.item));
  }

  private flag(table: string, project: string, item: string, on: boolean): void {
    if (on) this.db.prepare(`INSERT OR IGNORE INTO ${table} (project, item) VALUES (?, ?)`).run(project, item);
    else this.db.prepare(`DELETE FROM ${table} WHERE project = ? AND item = ?`).run(project, item);
  }

  wasSent(project: string, item: string, kind: string, key: string): boolean {
    return !!this.db.prepare(`SELECT 1 FROM ${this.t.sent} WHERE project = ? AND item = ? AND kind = ? AND key = ?`).get(project, item, kind, key);
  }

  sentLinearIds(project: string, item: string): Set<string> {
    return new Set(this.db.prepare(`SELECT linear_id FROM ${this.t.sent} WHERE project = ? AND item = ? AND linear_id != ''`).all(project, item).map((row: any) => row.linear_id));
  }

  markSent(project: string, item: string, kind: string, key: string, linearId = ""): void {
    this.db.prepare(`INSERT OR IGNORE INTO ${this.t.sent} (project, item, kind, key, linear_id) VALUES (?, ?, ?, ?, ?)`).run(project, item, kind, key, linearId);
  }

  // The id an issue for the item was or is being created under, kept from
  // before Linear is asked until the item is unlinked.
  pendingIssue(project: string, item: string): string | undefined {
    return this.db.prepare(`SELECT key FROM ${this.t.sent} WHERE project = ? AND item = ? AND kind = 'create'`).get(project, item)?.key;
  }

  // Kept apart from sent, which an unlink clears: taking the label off an
  // item shareNew has shared must stay final after the item is unlinked.
  wasShared(project: string, item: string): boolean {
    return !!this.db.prepare(`SELECT 1 FROM ${this.t.shared} WHERE project = ? AND item = ?`).get(project, item);
  }

  markShared(project: string, item: string): void {
    this.db.prepare(`INSERT OR IGNORE INTO ${this.t.shared} (project, item) VALUES (?, ?)`).run(project, item);
  }

  since(project: string): string | undefined {
    return this.db.prepare(`SELECT since FROM ${this.t.cursor} WHERE project = ?`).get(project)?.since;
  }

  setSince(project: string, since: string): void {
    this.db.prepare(`INSERT INTO ${this.t.cursor} (project, since) VALUES (?, ?) ON CONFLICT (project) DO UPDATE SET since = excluded.since`).run(project, since);
  }

  note(project: string, item: string, text: string, at = new Date().toISOString()): void {
    this.db.prepare(`INSERT INTO ${this.t.activity} (at, project, item, text) VALUES (?, ?, ?, ?)`).run(at, project, item, text);
    this.db.prepare(`DELETE FROM ${this.t.activity} WHERE rowid NOT IN (SELECT rowid FROM ${this.t.activity} ORDER BY rowid DESC LIMIT ${KEEP_ACTIVITY})`).run();
  }

  activity(limit = 50): Activity[] {
    return this.db.prepare(`SELECT at, project, item, text FROM ${this.t.activity} ORDER BY rowid DESC LIMIT ?`).all(limit);
  }
}

function linkOf(row: any): Link {
  return {
    project: row.project,
    item: row.item,
    issueId: row.issue_id,
    identifier: row.identifier,
    url: row.url,
    linkedAt: row.linked_at,
    lastLedger: row.last_ledger,
    lastLinear: row.last_linear,
    diverged: row.diverged,
    profile: row.profile,
  };
}
