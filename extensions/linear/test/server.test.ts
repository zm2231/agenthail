import assert from "node:assert/strict";
import { DatabaseSync } from "node:sqlite";
import { test } from "node:test";
import server from "../server.ts";
import { Clock, FakeLedger, FakeLinear, TEAM } from "./fakes.ts";

function load() {
  const clock = new Clock();
  clock.t = Date.now();
  const linear = new FakeLinear(clock.now);
  const ledger = new FakeLedger(clock.now);
  const actions = new Map<string, (input: any, ctx: any) => any>();
  const handlers = new Map<string, (event: any) => any>();
  const jobs = new Map<string, any>();
  const badges: unknown[] = [];
  server({
    id: "linear",
    dir: "/nonexistent",
    db: new DatabaseSync(":memory:"),
    table: (name: string) => `linear_${name}`,
    log: () => {},
    action: (name: string, handler: any) => actions.set(name, handler),
    job: (job: any) => jobs.set(job.name, job),
    source: () => {},
    on: (type: string, handler: any) => handlers.set(type, handler),
    badge: (value: unknown) => badges.push(value),
    call: (tool: string, args: any) => ledger.call(tool, args),
    fetch: (mount: string, path: string, init: any) => {
      assert.equal(mount, "api");
      return linear.fetch(path, init);
    },
  });
  const act = (name: string, input: unknown, kind = "person") => actions.get(name)!(input, { caller: { kind } });
  return { linear, ledger, act, handlers, jobs, badges };
}

test("only the person sets up a project; a session may link, and the page reads what differs", async () => {
  const ext = load();
  assert.equal(ext.jobs.get("sync").everySeconds, 60);
  await assert.rejects(ext.act("configure", { project: "widgets", teamKey: TEAM.key }, "session"), (e: any) => e.code === "forbidden");
  await ext.act("configure", { project: "widgets", teamKey: TEAM.key });
  await assert.rejects(ext.act("remove", { project: "widgets" }, "session"), (e: any) => e.code === "forbidden");
  await assert.rejects(ext.act("backfill", { project: "widgets", dryRun: false }, "session"), (e: any) => e.code === "forbidden");
  assert.equal((await ext.act("backfill", { project: "widgets" })).dryRun, true, "backfill without dryRun: false created issues");

  const issue = ext.linear.add("Claimed work", "Todo");
  const item = ext.ledger.add("Claimed work", { labels: ["linear"], state: "in_progress", assignee: "worker" });
  await ext.act("link", { project: "widgets", item: item.id, issue: issue.identifier }, "session");
  assert.equal(ext.linear.stateOf(issue), "In Progress");

  ext.linear.move(issue, "Done");
  await ext.act("sync", { project: "widgets" });
  const state = await ext.act("state", {});
  const [project] = state.projects;
  assert.equal(project.config.project, ext.ledger.key);
  assert.match(project.links[0].diverged, /Linear moved it to Done/);
  assert.equal(ext.badges.at(-1), 1);
});

test("a ledger change is sent at once without polling Linear", async () => {
  const ext = load();
  await ext.act("configure", { project: "widgets", teamKey: TEAM.key });
  const issue = ext.linear.add("Moves", "Todo");
  const item = ext.ledger.add("Moves", { labels: ["linear"] });
  await ext.act("link", { project: "widgets", item: item.id, issue: issue.identifier });
  ext.linear.calls.length = 0;
  item.state = "parked";
  await ext.handlers.get("ledger.changed")!({ type: "ledger.changed", data: { projectKey: ext.ledger.key } });
  await ext.act("sync", { project: "widgets" });
  assert.equal(ext.linear.stateOf(issue), "Backlog");
  assert.deepEqual(ext.linear.calls.slice(0, 1), ["LinearSetState"], "the ledger change asked Linear before sending");
  await ext.handlers.get("ledger.changed")!({ type: "ledger.changed", data: { projectKey: "repo:example.com/acme/other" } });
});

// Holds the reads a sync run makes of the project's items until released.
function holdRuns(ext: ReturnType<typeof load>) {
  let release = () => {};
  const held = new Promise<void>((resolve) => (release = resolve));
  const call = ext.ledger.call;
  ext.ledger.call = async (tool, args) => {
    const answer = await call(tool, args);
    if (args.view === "work") await held;
    return answer;
  };
  return release;
}

const settle = () => new Promise((resolve) => setImmediate(resolve));

test("a move in Linear right after an issue is linked is followed, not undone by the sync the link set off", async () => {
  const ext = load();
  await ext.act("configure", { project: "widgets", teamKey: TEAM.key });
  const issue = ext.linear.add("Parse dates", "Backlog");
  const item = ext.ledger.add("Parse dates", { labels: ["linear"] });
  const release = holdRuns(ext);
  const fetch = ext.linear.fetch;
  ext.linear.fetch = async (path, init) => {
    if (init.body.operationName === "LinearSetState") {
      ext.linear.fetch = fetch;
      ext.handlers.get("ledger.changed")!({ type: "ledger.changed", data: { projectKey: ext.ledger.key } });
      await settle();
    }
    return fetch(path, init);
  };
  await ext.act("link", { project: "widgets", item: item.id, issue: issue.identifier });
  assert.equal(ext.linear.stateOf(issue), "Todo");

  ext.linear.move(issue, "Canceled");
  release();
  await ext.act("sync", { project: "widgets" });
  assert.equal(ext.linear.stateOf(issue), "Canceled");
  assert.equal(item.state, "closed");
});

test("once an item is unlinked, a sync already under way sends nothing more to its issue", async () => {
  const ext = load();
  await ext.act("configure", { project: "widgets", teamKey: TEAM.key });
  const issue = ext.linear.add("Parse dates", "Todo");
  const item = ext.ledger.add("Parse dates", { labels: ["linear"] });
  await ext.act("link", { project: "widgets", item: item.id, issue: issue.identifier });
  const release = holdRuns(ext);
  item.state = "parked";
  const syncing = ext.act("sync", { project: "widgets" });
  await settle();
  let writes = -1;
  const unlinking = ext.act("unlink", { project: "widgets", item: item.id }).then(() => (writes = ext.linear.writes().length));
  await settle();
  release();
  await Promise.all([syncing, unlinking]);
  assert.equal(ext.linear.writes().length, writes);
});
