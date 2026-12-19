import type { DatabaseSync, SQLInputValue } from "node:sqlite";

export interface Sql {
  run(sql: string, ...params: unknown[]): void;
  all<R = Record<string, unknown>>(sql: string, ...params: unknown[]): R[];
  tx<T>(fn: () => T): T;
}

export interface Context {
  release(proxy: string): Promise<string[]>;
  sql: Sql;
  states: string;
}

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
