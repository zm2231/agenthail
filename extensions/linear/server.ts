import { Ledger } from "./lib/ledger.ts";
import { Linear } from "./lib/linear.ts";
import { Runner } from "./lib/runner.ts";
import { Store } from "./lib/store.ts";
import { backfill, configure, importIssue, link, projectKey, syncProject, unlink, type Deps, type ProjectResult } from "./lib/sync.ts";

const MOUNT = "api";
const PERSON = new Set(["person", "device", "host"]);

function text(value: unknown): string {
  return typeof value === "string" ? value.trim() : "";
}

function refuse(code: string, message: string): Error {
  return Object.assign(new Error(message), { code });
}

export default function (ah: any) {
  const store = new Store(ah.db, ah.table);
  const deps: Deps = {
    ledger: new Ledger((tool, args) => ah.call(tool, args)),
    linear: new Linear((path, init) => ah.fetch(MOUNT, path, init)),
    store,
    actor: `extension:${ah.id}`,
    now: () => new Date(),
  };
  const last = new Map<string, ProjectResult & { at: string }>();
  const runner = new Runner((project, poll) => syncProject(deps, project, { poll }));
  const badge = () => {
    const diverged = store.configs().reduce((n, { config }) => n + store.links(config.project).filter((l) => l.diverged).length, 0);
    try {
      ah.badge(diverged || null);
    } catch (error: any) {
      ah.log(`badge: ${error?.message ?? error}`);
    }
  };

  const run = async (project: string, poll = true): Promise<ProjectResult> => {
    const result = await runner.run(project, poll);
    last.set(project, { ...result, at: new Date().toISOString() });
    if (result.error) ah.log(`sync ${project}: ${result.error}`);
    badge();
    return result;
  };

  // Changes to a project's links and its sync runs read a link and write it
  // back around calls to Linear and the ledger, so they take turns.
  const alone = async <T>(named: unknown, work: (project: string) => Promise<T>): Promise<T> => {
    const project = await projectKey(deps, text(named));
    return runner.exclusive(project, () => work(project));
  };

  const personOnly = (ctx: any, why = "Only the person sets up which projects sync with Linear, from the Linear page.") => {
    if (!PERSON.has(ctx?.caller?.kind)) throw refuse("forbidden", why);
  };

  ah.action("state", () => ({
    projects: store.configs().map(({ config, states }) => ({
      config,
      states: states.map((s) => s.name),
      links: store.links(config.project),
      last: last.get(config.project) ?? null,
    })),
    activity: store.activity(),
  }));

  ah.action("configure", async (input: any, ctx: any) => {
    personOnly(ctx);
    const { config } = await configure(deps, input);
    await run(config.project);
    return { config };
  });

  ah.action("remove", async (input: any, ctx: any) => {
    personOnly(ctx);
    return alone(input?.project, async (project) => {
      if (!store.saved(project)) throw refuse("not_found", `${text(input?.project)} is not set up`);
      store.removeConfig(project);
      deps.ledger.forget(project);
      badge();
      return { removed: project };
    });
  });

  ah.action("backfill", async (input: any, ctx: any) => {
    personOnly(ctx, "Only the person creates Linear issues for existing items, from the Linear page.");
    if (input?.dryRun !== false) return backfill(deps, text(input?.project), true);
    const result = await alone(input?.project, (project) => backfill(deps, project, false));
    badge();
    return result;
  });

  ah.action("link", (input: any) => alone(input?.project, (project) => link(deps, project, text(input?.item), text(input?.issue))));
  ah.action("import", (input: any) => alone(input?.project, (project) => importIssue(deps, project, text(input?.issue), text(input?.parent) || undefined)));
  ah.action("unlink", async (input: any) => {
    await alone(input?.project, (project) => unlink(deps, project, text(input?.item)));
    badge();
    return { unlinked: text(input?.item) };
  });
  ah.action("sync", async (input: any) => {
    const named = text(input?.project);
    const projects = named ? [await projectKey(deps, named)] : store.configs().map((s) => s.config.project);
    return { results: await Promise.all(projects.map((project) => run(project))) };
  });

  ah.job({
    name: "sync",
    everySeconds: 60,
    run: async () => {
      const results = await Promise.all(store.configs().map(({ config }) => run(config.project)));
      const failed = results.filter((r) => r.error);
      if (failed.length) throw new Error(failed.map((r) => `${r.project}: ${r.error}`).join("; "));
    },
  });

  ah.on("ledger.changed", (event: any) => {
    const project = event?.data?.projectKey;
    if (project && store.saved(project)) void run(project, false);
  });
}
