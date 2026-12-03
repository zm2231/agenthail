import type { DatabaseSync, SQLInputValue } from "node:sqlite";

export interface Sql {
  run(sql: string, ...params: unknown[]): void;
  all<R = Record<string, unknown>>(sql: string, ...params: unknown[]): R[];
  tx<T>(fn: () => T): T;
}

export interface Fetched {
  status: number;
  ok: boolean;
  json(): unknown;
}

export interface Context {
  fetch(path: string): Promise<Fetched>;
  release(proxy: string): Promise<string[]>;
  sql: Sql;
  t: Tables;
  now(): Date;
}

export function tables(table: (name: string) => string) {
  return {
    accounts: table("accounts"),
    requests: table("usage_requests"),
    cursor: table("usage_cursor"),
    gaps: table("usage_gaps"),
    daily: table("usage_daily"),
  };
}

export type Tables = ReturnType<typeof tables>;

export function sqlOn(db: DatabaseSync): Sql {
  return {
    run: (sql, ...params) => void db.prepare(sql).run(...(params as SQLInputValue[])),
    all: <R>(sql: string, ...params: unknown[]) => db.prepare(sql).all(...(params as SQLInputValue[])) as R[],
    tx: (fn) => {
      db.exec("BEGIN");
      try {
        const out = fn();
        db.exec("COMMIT");
        return out;
      } catch (e) {
        db.exec("ROLLBACK");
        throw e;
      }
    },
  };
}
