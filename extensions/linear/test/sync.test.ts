import assert from "node:assert/strict";
import { DatabaseSync } from "node:sqlite";
import { test } from "node:test";
import { Store } from "../lib/store.ts";
import { backfill, configure, importIssue, link, planInbound, syncProject, unlink } from "../lib/sync.ts";
import { setup, TEAM } from "./fakes.ts";

const TEAM_RULES = {
  outbound: [
    { state: "open", linear: "Todo" },
    { state: "parked", linear: "Backlog" },
    { state: "in_progress", linear: "In Progress" },
    { state: "blocked", linear: "Waiting" },
    { state: "in_review", linear: "In Review" },
    { state: "in_review", phase: "verify", linear: "Ready for QA" },
    { state: "done", linear: "Done" },
    { state: "closed", linear: "Canceled" },
  ],
  inbound: [
    { linear: "Backlog", state: "parked" },
    { linear: "Ready", state: "open" },
    { linear: "Todo", state: "open" },
    { linear: "In Progress", state: "in_progress" },
    { linear: "Waiting", state: "blocked" },
    { linear: "In Review", state: "in_review" },
    { linear: "Ready for QA", state: "in_review", phase: "verify" },
    { linear: "Done", state: "done" },
    { linear: "Canceled", state: "closed" },
    { linear: "Duplicate", state: "closed" },
  ],
};

async function configured(extra: Record<string, unknown> = {}) {
  const env = setup();
  await configure(env.deps, { project: "widgets", teamKey: TEAM.key, ...TEAM_RULES, ...extra });
  env.clock.tick();
  return env;
}

const poll = (env: ReturnType<typeof setup>) => syncProject(env.deps, env.ledger.key, { poll: true });

test("setting up a project resolves the team and its ledger, and refuses a state the team does not have", async () => {
  const env = setup();
  const { config } = await configure(env.deps, { project: "widgets", teamKey: "acme" });
  assert.deepEqual([config.project, config.teamId, config.teamKey, config.label, config.winner], [env.ledger.key, TEAM.id, TEAM.key, "linear", "ledger"]);
  await assert.rejects(configure(env.deps, { project: "widgets", teamKey: TEAM.key, inbound: [{ linear: "Triage", state: "open" }] }), /no state Triage/);
  env.linear.dropState("Duplicate");
  const { config: defaults } = await configure(env.deps, { project: "widgets", teamKey: TEAM.key });
  assert.ok(!defaults.inbound.some((r) => r.linear === "Duplicate"), "a default rule for a state the team lacks was kept");
  await assert.rejects(configure(env.deps, { project: "widgets", teamKey: "OTHER" }), /no Linear team OTHER/);
  await assert.rejects(configure(env.deps, { project: "elsewhere", teamKey: TEAM.key }), /not granted/);
});

test("an item without the shareable label sends nothing to Linear, and once labelled sends only what comes after", async () => {
  const env = await configured();
  const issue = env.linear.add("Parse the contract dates", "Todo");
  const item = env.ledger.add("Parse dates", { state: "in_progress", assignee: "worker" });
  env.ledger.note(item, "worker", "comment", "a client figure: 42");
  env.ledger.note(item, "daemon", "log", "PR opened: https://github.com/acme/widgets/pull/7");

  await link(env.deps, "widgets", item.id, `https://linear.app/acme/issue/${issue.identifier}/parse-the-contract-dates`);
  assert.deepEqual(env.linear.writes(), [], "a private item reached Linear");
  assert.ok(item.labels.includes(`linear:${issue.identifier.toLowerCase()}`));
  assert.ok(env.ledger.notes(item).includes(`Linked to Linear ${issue.identifier}`));

  env.clock.tick();
  env.ledger.note(item, "worker", "comment", "still private");
  await poll(env);
  assert.deepEqual(env.linear.writes(), []);

  item.labels.push("linear");
  env.clock.tick();
  env.ledger.note(item, "worker", "comment", "shared now");
  item.state = "in_review";
  await poll(env);
  assert.equal(env.linear.stateOf(issue), "In Review");
  assert.deepEqual(issue.attachments.map((a) => a.title).sort(), ["Agenthail W1", "Pull request"]);
  assert.deepEqual(issue.comments.map((c) => c.body), ["shared now"], "a comment made while the item was private went out");
});

test("the ledger's phase picks a more specific Linear state, and Linear's states map back many to one", async () => {
  const env = await configured();
  const issue = env.linear.add("Verify totals");
  const item = env.ledger.add("Verify totals", { labels: ["linear"], state: "in_review", phase: "verify", assignee: "worker" });
  await link(env.deps, "widgets", item.id, issue.identifier);
  assert.equal(env.linear.stateOf(issue), "Ready for QA");

  const other = env.linear.add("Second", "Ready");
  const open = env.ledger.add("Second", { labels: ["linear"] });
  await link(env.deps, "widgets", open.id, other.identifier);
  assert.equal(env.linear.stateOf(other), "Ready", "an open item already in a Linear state that maps to open is left there");
  assert.equal(open.state, "open");
});

test("Linear moves the ledger only where an outside tool may, and marks the rest as differing", async () => {
  const env = await configured();
  const cases = [
    { from: { state: "open" }, linear: "Backlog", want: "parked" },
    { from: { state: "in_progress", assignee: "worker" }, linear: "Waiting", want: "blocked" },
    { from: { state: "in_progress", assignee: "worker" }, linear: "Canceled", want: "closed" },
    { from: { state: "parked" }, linear: "Todo", want: "open" },
    { from: { state: "closed" }, linear: "Waiting", want: "blocked" },
    { from: { state: "open" }, linear: "Done", want: "done" },
  ];
  for (const c of cases) {
    const issue = env.linear.add(`${c.from.state} to ${c.linear}`);
    const item = env.ledger.add(issue.title, { labels: ["linear"], ...c.from });
    await link(env.deps, "widgets", item.id, issue.identifier);
    env.clock.tick();
    env.linear.move(issue, c.linear);
    env.clock.tick();
    await poll(env);
    assert.equal(item.state, c.want, `${c.from.state} after Linear moved to ${c.linear}`);
    assert.equal(env.store.link(env.ledger.key, item.id)!.diverged, "");
  }

  const gated = [
    { from: { state: "in_progress", assignee: "worker" }, linear: "Done" },
    { from: { state: "open" }, linear: "In Progress" },
    { from: { state: "in_progress", assignee: "worker" }, linear: "In Review" },
    { from: { state: "in_review", assignee: "worker" }, linear: "Ready for QA" },
    { from: { state: "open", clauseId: "C1" }, linear: "Done" },
  ];
  for (const g of gated) {
    const issue = env.linear.add(`${g.from.state} to ${g.linear}`);
    const item = env.ledger.add(issue.title, { labels: ["linear"], ...g.from });
    await link(env.deps, "widgets", item.id, issue.identifier);
    env.clock.tick();
    env.linear.move(issue, g.linear);
    env.clock.tick();
    await poll(env);
    await poll(env);
    const linked = env.store.link(env.ledger.key, item.id)!;
    assert.equal(item.state, g.from.state, `${g.from.state} was forced to follow ${g.linear}`);
    assert.match(linked.diverged, new RegExp(`Linear moved it to ${g.linear}`));
    assert.equal(env.ledger.notes(item).filter((l) => l.startsWith(`Linear ${issue.identifier} differs`)).length, 1, "the difference is logged once");
    assert.equal(env.linear.stateOf(issue), g.linear, "Linear is not set back while only Linear moved");
  }
});

test("when both sides moved, the side the person chose wins", async () => {
  for (const winner of ["ledger", "linear"]) {
    const env = await configured({ winner });
    const issue = env.linear.add("Both moved");
    const item = env.ledger.add("Both moved", { labels: ["linear"] });
    await link(env.deps, "widgets", item.id, issue.identifier);
    env.clock.tick();
    env.linear.move(issue, "Backlog");
    item.state = "blocked";
    env.clock.tick();
    await poll(env);
    if (winner === "ledger") {
      assert.equal(env.linear.stateOf(issue), "Waiting");
      assert.equal(item.state, "blocked");
    } else {
      assert.equal(item.state, "parked");
      assert.equal(env.linear.stateOf(issue), "Backlog");
    }
  }
});

test("comments cross once each way and never echo back", async () => {
  const env = await configured();
  const issue = env.linear.add("Talk");
  const item = env.ledger.add("Talk", { labels: ["linear"] });
  await link(env.deps, "widgets", item.id, issue.identifier);
  env.clock.tick();
  env.linear.say(issue, "Dana", "from the tracker");
  env.ledger.note(item, "worker", "comment", "from the ledger");
  env.clock.tick();
  await poll(env);
  env.clock.tick();
  await poll(env);
  await poll(env);
  assert.deepEqual(item.timeline.filter((e) => e.kind === "comment").map((e) => e.text), [`Linked to Linear ${issue.identifier}`, "from the ledger", `Dana on Linear ${issue.identifier}: from the tracker`]);
  assert.deepEqual(issue.comments.map((c) => c.body), ["from the tracker", "from the ledger"]);
});

test("a long Linear thread is read to its end, and only linked issues are asked about", async () => {
  const env = await configured();
  const issue = env.linear.add("Long thread");
  const unrelated = env.linear.add("Not linked");
  for (let i = 0; i < 230; i++) env.linear.say(issue, "Dana", `old ${i}`);
  const item = env.ledger.add("Long thread", { labels: ["linear"] });
  await link(env.deps, "widgets", item.id, issue.identifier);
  env.clock.tick();
  env.linear.say(issue, "Dana", "the newest");
  env.linear.say(unrelated, "Dana", "elsewhere");
  env.clock.tick();
  await poll(env);
  assert.deepEqual(item.timeline.filter((e) => e.kind === "comment" && e.text.startsWith("Dana")).map((e) => e.text), [`Dana on Linear ${issue.identifier}: the newest`]);
});

test("importing an issue makes a shareable item that follows the issue's state", async () => {
  const env = await configured();
  const issue = env.linear.add("Handle renewals", "Waiting");
  const linked = await importIssue(env.deps, "widgets", issue.identifier);
  const item = env.ledger.items.get(linked.item)!;
  assert.equal(item.text, "Handle renewals");
  assert.equal(item.description, "About Handle renewals");
  assert.deepEqual(item.labels.sort(), ["linear", `linear:${issue.identifier.toLowerCase()}`]);
  assert.equal(item.state, "blocked");
  await assert.rejects(importIssue(env.deps, "widgets", issue.identifier), /already linked/);
  await assert.rejects(link(env.deps, "widgets", item.id, env.linear.add("x").identifier), /already linked/);

  await unlink(env.deps, "widgets", item.id);
  assert.deepEqual(item.labels, ["linear"]);
  env.clock.tick();
  env.linear.move(issue, "Done");
  env.clock.tick();
  await poll(env);
  assert.equal(item.state, "blocked", "an unlinked item still followed Linear");
});

test("a shareable item added under a chosen feature gets a Linear issue, and only that one", async () => {
  const env = await configured({ create: [{ feature: "F1" }] });
  const feature = env.ledger.add("Renewals", { state: "open" });
  feature.id = "F1";
  const shared = env.ledger.add("Under the feature", { parent: "F1", labels: ["linear"], description: "details" });
  const unshared = env.ledger.add("Private under the feature", { parent: "F1" });
  const elsewhere = env.ledger.add("Elsewhere", { labels: ["linear"] });
  await poll(env);
  await poll(env);
  const created = [...env.linear.issues.values()];
  assert.deepEqual(created.map((i) => [i.title, i.description]), [["Under the feature", "details"]]);
  assert.equal(env.linear.stateOf(created[0]), "Todo");
  assert.ok(shared.labels.includes(`linear:${created[0].identifier.toLowerCase()}`));
  assert.ok(!unshared.labels.some((l) => l.startsWith("linear:")) && !elsewhere.labels.some((l) => l.startsWith("linear:")));
});

test("an item that was there before its create rule gets no issue by itself, however often the config is saved", async () => {
  const env = setup();
  const before = env.ledger.add("There before", { parent: "F1", labels: ["linear"] });
  env.clock.tick();
  await configure(env.deps, { project: "widgets", teamKey: TEAM.key, create: [{ feature: "F1" }] });
  env.clock.tick();
  const after = env.ledger.add("Added after", { parent: "F1", labels: ["linear"] });
  env.clock.tick();
  await configure(env.deps, { project: "widgets", teamKey: TEAM.key, winner: "linear", create: [{ feature: "F1" }, { feature: "F2" }] });
  await poll(env);
  await poll(env);
  assert.deepEqual([...env.linear.issues.values()].map((i) => i.title), ["Added after"]);
  assert.ok(!before.labels.some((l) => l.startsWith("linear:")));
  assert.ok(after.labels.some((l) => l.startsWith("linear:")));
});

test("a create rule for any item covers items without a more specific rule, in the project's team", async () => {
  const env = await configured({ create: [{ feature: "*" }, { feature: "F1", projectId: "lin-project-1" }] });
  env.ledger.add("No feature", { labels: ["linear"] });
  env.ledger.add("Under F1", { parent: "F1", labels: ["linear"] });
  env.ledger.add("Under F2", { parent: "F2", labels: ["linear"] });
  env.ledger.add("Not shareable", { parent: "F2" });
  await poll(env);
  const created = Object.fromEntries([...env.linear.issues.values()].map((i) => [i.title, i.created]));
  assert.deepEqual(created, {
    "No feature": { teamId: TEAM.id },
    "Under F1": { teamId: TEAM.id, projectId: "lin-project-1" },
    "Under F2": { teamId: TEAM.id },
  });
  await assert.rejects(configure(env.deps, { project: "widgets", teamKey: TEAM.key, create: [{ feature: "*" }, { feature: "*" }] }), /create names \* twice/);
});

test("with shareNew, every item added from then on is shareable, and nothing that was there changes", async () => {
  const env = setup();
  const before = env.ledger.add("There before");
  await configure(env.deps, { project: "widgets", teamKey: TEAM.key, create: [{ feature: "*" }] });
  const unshared = env.ledger.add("Added while shareNew is off");
  await poll(env);
  assert.deepEqual([before.labels, unshared.labels], [[], []], "items became shareable without shareNew");

  env.clock.tick();
  await configure(env.deps, { project: "widgets", teamKey: TEAM.key, create: [{ feature: "*" }], shareNew: true });
  const sameSecond = env.ledger.add("Added in the second shareNew was turned on");
  env.clock.tick(1);
  const added = env.ledger.add("Added with shareNew on");
  env.clock.tick();
  await configure(env.deps, { project: "widgets", teamKey: TEAM.key, create: [{ feature: "*" }], shareNew: true, winner: "linear" });
  await poll(env);
  assert.deepEqual([before.labels, unshared.labels, sameSecond.labels], [[], [], []], "turning shareNew on changed items that were there");
  assert.ok(added.labels.includes("linear"));
  assert.deepEqual([...env.linear.issues.values()].map((i) => i.title), ["Added with shareNew on"]);
  await assert.rejects(configure(env.deps, { project: "widgets", teamKey: TEAM.key, shareNew: "yes" }), /shareNew is true or false/);
});

async function sharingNew() {
  const env = setup();
  await configure(env.deps, { project: "widgets", teamKey: TEAM.key, ...TEAM_RULES, create: [{ feature: "*" }], shareNew: true });
  env.clock.tick();
  return env;
}

const unlabel = (item: { labels: string[] }, label: string) => {
  item.labels = item.labels.filter((l) => l !== label);
};

test("shareNew labels a new item once, and removing the label keeps it out of Linear", async () => {
  const env = await sharingNew();
  const item = env.ledger.add("Added with shareNew on");
  await poll(env);
  assert.ok(item.labels.includes("linear"));
  assert.equal(env.linear.issues.size, 1);

  await unlink(env.deps, env.ledger.key, item.id);
  unlabel(item, "linear");
  for (let i = 0; i < 3; i++) {
    env.clock.tick();
    await poll(env);
  }
  assert.deepEqual(item.labels, [], "a removed shareable label came back");
  assert.equal(env.linear.issues.size, 1, "an item taken out of Linear got a new issue");
  assert.deepEqual((await backfill(env.deps, env.ledger.key, true)).items, []);

  const never = env.ledger.add("Kept out before its first sync");
  const labelled = env.ledger.add("Labelled by hand", { labels: ["linear"] });
  await poll(env);
  unlabel(labelled, "linear");
  env.clock.tick();
  await poll(env);
  assert.ok(never.labels.includes("linear"), "a new item never seen was not shared");
  assert.ok(!labelled.labels.includes("linear"), "an item first seen with the label was relabelled");
});

test("after an upgrade, items already shared as new stay as the person left them", async () => {
  const env = await sharingNew();
  const db = new DatabaseSync(":memory:");
  const table = (name: string) => `linear_${name}`;
  env.deps.store = new Store(db, table);
  await configure(env.deps, { project: "widgets", teamKey: TEAM.key, ...TEAM_RULES, shareNew: true });
  env.clock.tick();
  const optedOut = env.ledger.add("Shared, then taken out");
  const stillShared = env.ledger.add("Shared and kept", { labels: ["linear"] });
  const fresh = env.ledger.add("Never seen");
  env.deps.store.note(env.ledger.key, optedOut.id, "Shared as a new item");
  env.deps.store.note(env.ledger.key, stillShared.id, "Shared as a new item");
  env.deps.store = new Store(db, table);

  await poll(env);
  assert.deepEqual([optedOut.labels, stillShared.labels, fresh.labels], [[], ["linear"], ["linear"]]);
  unlabel(stillShared, "linear");
  unlabel(fresh, "linear");
  env.clock.tick();
  await poll(env);
  assert.deepEqual([optedOut.labels, stillShared.labels, fresh.labels], [[], [], []], "a removed shareable label came back");
});

test("backfill creates one issue for each existing item a rule covers, and a run cut short never makes a second", async () => {
  const env = setup();
  const first = env.ledger.add("First", { parent: "F1", labels: ["linear"] });
  const second = env.ledger.add("Second", { parent: "F1", labels: ["linear"] });
  env.ledger.add("No rule covers it", { labels: ["linear"] });
  env.ledger.add("Not shareable", { parent: "F1" });
  env.ledger.add("Finished", { parent: "F1", labels: ["linear"], state: "done" });
  env.ledger.add("Labelled by hand", { parent: "F1", labels: ["linear", "linear:acme-99"] });
  const linked = env.ledger.add("Linked", { parent: "F1", labels: ["linear"] });
  env.clock.tick();
  await configure(env.deps, { project: "widgets", teamKey: TEAM.key, create: [{ feature: "F1", projectId: "lin-project-1" }] });
  await link(env.deps, "widgets", linked.id, env.linear.add("Linked").identifier);
  await poll(env);
  const issues = () => [...env.linear.issues.values()].filter((i) => i.created).map((i) => i.title);
  assert.deepEqual(issues(), [], "a sync created issues for items that were already there");

  const plan = await backfill(env.deps, "widgets", true);
  assert.deepEqual(plan.items, [
    { item: first.id, text: "First", feature: "F1", projectId: "lin-project-1" },
    { item: second.id, text: "Second", feature: "F1", projectId: "lin-project-1" },
  ]);
  assert.deepEqual(issues(), [], "a dry run created issues");

  env.linear.loseNextCreate = true;
  const cut = await backfill(env.deps, "widgets", false);
  assert.match(cut.error ?? "", new RegExp(`^${first.id}: `));
  assert.deepEqual(issues(), ["First"]);

  const resumed = await backfill(env.deps, "widgets", false);
  assert.equal(resumed.error, undefined);
  assert.deepEqual(resumed.items.map((i) => i.item), [first.id, second.id]);
  assert.deepEqual(issues(), ["First", "Second"], "resuming made a second issue");
  const lost = [...env.linear.issues.values()].find((i) => i.title === "First")!;
  assert.ok(first.labels.includes(`linear:${lost.identifier.toLowerCase()}`));
  assert.equal(env.store.link(env.ledger.key, first.id)?.issueId, lost.id);

  assert.deepEqual((await backfill(env.deps, "widgets", false)).items, []);
  await poll(env);
  assert.deepEqual(issues(), ["First", "Second"]);
});

test("a backfill that runs long stops between items and says how many are left", async () => {
  const env = setup();
  for (const text of ["One", "Two", "Three"]) env.ledger.add(text, { labels: ["linear"] });
  env.clock.tick();
  await configure(env.deps, { project: "widgets", teamKey: TEAM.key, create: [{ feature: "*" }] });
  env.linear.onCreate = () => env.clock.tick(25);
  const part = await backfill(env.deps, "widgets", false);
  assert.deepEqual([part.items.map((i) => i.text), part.remaining], [["One"], 2]);
  const rest = await backfill(env.deps, "widgets", false);
  const last = await backfill(env.deps, "widgets", false);
  assert.deepEqual([...rest.items, ...last.items].map((i) => i.text), ["Two", "Three"]);
  assert.equal(last.remaining, undefined);
});

test("a ledger whose pages outgrow the tool result cap is read in smaller pages to its end", async () => {
  const env = await configured();
  const long = "a long description ".repeat(60);
  const items = Array.from({ length: 85 }, (_, n) => env.ledger.add(`Item ${n}`, { description: long }));
  const issue = env.linear.add("The last one");
  const last = items[items.length - 1];
  await link(env.deps, "widgets", last.id, issue.identifier);
  last.labels.push("linear");
  last.state = "blocked";
  const result = await syncProject(env.deps, env.ledger.key, { poll: false });
  assert.equal(result.error, undefined);
  assert.equal(env.linear.stateOf(issue), "Waiting", "the item past the first pages was never read");
  assert.ok(env.ledger.reads.some((limit) => limit < 25), "no page was asked for again smaller");

  env.ledger.add("Too big to read", { description: "x".repeat(20000) });
  await assert.rejects(syncProject(env.deps, env.ledger.key, { poll: false }), new RegExp(`the ledger item after ${last.id} in .* does not fit in one read`));
});

test("a ledger change alone does not ask Linear anything", async () => {
  const env = await configured();
  const issue = env.linear.add("Quiet");
  const item = env.ledger.add("Quiet", { labels: ["linear"] });
  await link(env.deps, "widgets", item.id, issue.identifier);
  env.linear.calls.length = 0;
  item.state = "blocked";
  await syncProject(env.deps, env.ledger.key, { poll: false });
  assert.deepEqual(env.linear.calls, ["LinearSetState"]);
  assert.equal(env.linear.stateOf(issue), "Waiting");
});

test("the inbound plan uses only the actions an extension may take", () => {
  const item = (state: string, extra = {}) => ({ id: "W1", text: "", description: "", state, phase: "", assignee: "", clauseId: "", parent: "", labels: [], timeline: [], ...extra }) as any;
  assert.deepEqual(planInbound(item("done"), { state: "blocked" }, "ACME-1", "Waiting"), { steps: [{ action: "reopen" }, { action: "block", reason: "Waiting: Waiting in Linear (ACME-1)" }] });
  assert.deepEqual(planInbound(item("parked"), { state: "blocked" }, "ACME-1", "Waiting"), { steps: [{ action: "unpark" }, { action: "block", reason: "Waiting: Waiting in Linear (ACME-1)" }] });
  assert.ok("gated" in planInbound(item("in_progress", { assignee: "w" }), { state: "parked" }, "ACME-1", "Backlog"));
  assert.ok("gated" in planInbound(item("in_review", { assignee: "w" }), { state: "open" }, "ACME-1", "Todo"));
  assert.deepEqual(planInbound(item("in_review", { assignee: "w" }), { state: "closed" }, "ACME-1", "Canceled"), { steps: [{ action: "close", reason: "obsolete: Canceled in Linear (ACME-1)" }] });
});

const BUG_PROFILE = {
  label: "bug",
  linearLabels: ["Bug"],
  outbound: [
    { state: "open", linear: "Bug Review" },
    { state: "in_progress", linear: "In Progress" },
    { state: "closed", linear: "Canceled" },
  ],
  inbound: [
    { linear: "Bug Review", state: "open" },
    { linear: "Todo", state: "parked" },
  ],
};

const CHORE_PROFILE = { label: "chore", outbound: [{ state: "open", linear: "Backlog" }] };

test("an item's first configured profile label picks its rules, and the rest follow the project's", async () => {
  const env = await configured({ profiles: [BUG_PROFILE, CHORE_PROFILE] });
  const both = env.linear.add("Both labels");
  const bugItem = env.ledger.add("Both labels", { labels: ["linear", "chore", "bug"] });
  await link(env.deps, "widgets", bugItem.id, both.identifier);
  assert.equal(env.linear.stateOf(both), "Bug Review", "the first profile in the configured order did not win");

  const chore = env.linear.add("Chore", "Canceled");
  const choreItem = env.ledger.add("Chore", { labels: ["linear", "chore"] });
  await link(env.deps, "widgets", choreItem.id, chore.identifier);
  assert.equal(env.linear.stateOf(chore), "Backlog");

  const plain = env.linear.add("Plain", "Backlog");
  const plainItem = env.ledger.add("Plain", { labels: ["linear"] });
  await link(env.deps, "widgets", plainItem.id, plain.identifier);
  assert.equal(env.linear.stateOf(plain), "Todo");

  env.clock.tick();
  env.linear.move(both, "Todo");
  env.linear.move(chore, "Waiting");
  env.clock.tick();
  await poll(env);
  assert.equal(bugItem.state, "parked", "the bug rules did not map Linear back");
  assert.equal(choreItem.state, "blocked", "a profile without inbound rules did not follow the project's");
});

test("a profile label added after linking moves Linear only when its rules map the item elsewhere", async () => {
  const env = await configured({ profiles: [BUG_PROFILE] });
  const same = env.linear.add("Claimed", "In Progress");
  const claimed = env.ledger.add("Claimed", { labels: ["linear"], state: "in_progress", assignee: "worker" });
  await link(env.deps, "widgets", claimed.id, same.identifier);
  const moved = env.linear.add("Open", "Todo");
  const open = env.ledger.add("Open", { labels: ["linear"] });
  await link(env.deps, "widgets", open.id, moved.identifier);
  env.linear.calls.length = 0;

  claimed.labels.push("bug");
  await poll(env);
  assert.deepEqual(env.linear.writes(), [], "the same mapped state was pushed again");
  assert.equal(env.store.link(env.ledger.key, claimed.id)!.profile, "bug");

  open.labels.push("bug");
  await poll(env);
  assert.equal(env.linear.stateOf(moved), "Bug Review");
  assert.equal(open.state, "open", "the ledger followed Linear back under the new rules");

  open.labels.splice(open.labels.indexOf("bug"), 1);
  await poll(env);
  assert.equal(env.linear.stateOf(moved), "Todo", "dropping the label did not return to the project's rules");
});

test("a label change that meets a Linear move follows the side the person chose, under the item's new rules", async () => {
  for (const winner of ["ledger", "linear"]) {
    const env = await configured({ winner, profiles: [BUG_PROFILE] });
    const issue = env.linear.add("Raced", "Waiting");
    const item = env.ledger.add("Raced", { labels: ["linear"], state: "blocked" });
    await link(env.deps, "widgets", item.id, issue.identifier);
    env.clock.tick();
    item.labels.push("bug");
    env.linear.move(issue, "Todo");
    env.clock.tick();
    await poll(env);
    if (winner === "ledger") {
      assert.equal(item.state, "blocked", "the ledger lost a conflict it wins");
      assert.equal(env.linear.stateOf(issue), "Todo", "the bug rules map blocked nowhere, so Linear is left as it is");
    } else {
      assert.equal(item.state, "parked", "Linear's move was not followed by the bug rules");
      assert.equal(env.linear.stateOf(issue), "Todo");
    }
    assert.equal(env.store.link(env.ledger.key, item.id)!.profile, "bug");
  }
});

test("an imported issue takes a profile only from a Linear label configured for it", async () => {
  const env = await configured({ profiles: [BUG_PROFILE] });
  const bug = env.linear.add("Crash on save", "Bug Review");
  bug.labels.push("bug");
  const linked = await importIssue(env.deps, "widgets", bug.identifier);
  const item = env.ledger.items.get(linked.item)!;
  assert.ok(item.labels.includes("bug"));
  assert.equal(item.state, "open");
  assert.equal(env.linear.stateOf(bug), "Bug Review", "the import pushed a state of its own");

  const feature = env.linear.add("New report", "Todo");
  feature.labels.push("Feature");
  const plain = env.ledger.items.get((await importIssue(env.deps, "widgets", feature.identifier)).item)!;
  assert.deepEqual(plain.labels.sort(), ["linear", `linear:${feature.identifier.toLowerCase()}`]);
  assert.equal(plain.state, "open");
});

test("a profile is refused when it names a state the team lacks or reuses a label", async () => {
  const env = setup();
  const base = { project: "widgets", teamKey: TEAM.key };
  await assert.rejects(configure(env.deps, { ...base, profiles: [{ label: "bug", inbound: [{ linear: "Triage", state: "open" }] }] }), /no state Triage/);
  await assert.rejects(configure(env.deps, { ...base, profiles: [{ label: "linear", outbound: [] }] }), /is the shareable label/);
  await assert.rejects(configure(env.deps, { ...base, profiles: [CHORE_PROFILE, CHORE_PROFILE] }), /twice/);
  await assert.rejects(configure(env.deps, { ...base, profiles: [{ label: "bug" }] }), /give outbound or inbound/);
});

test("Linear never hears the project's key or repository", async () => {
  const env = await configured({ create: [{ feature: "F1" }], profiles: [BUG_PROFILE] });
  const feature = env.ledger.add("Renewals");
  feature.id = "F1";
  env.ledger.add("Created", { parent: "F1", labels: ["linear", "bug"] });
  const issue = env.linear.add("Linked");
  const item = env.ledger.add("Linked", { labels: ["linear"] });
  await link(env.deps, "widgets", item.id, issue.identifier);
  env.clock.tick();
  env.ledger.note(item, "worker", "comment", "a note");
  env.ledger.note(item, "daemon", "log", "PR opened: https://github.com/acme/widgets/pull/7");
  item.state = "blocked";
  await poll(env);
  const imported = env.linear.add("Imported", "Waiting");
  await importIssue(env.deps, "widgets", imported.identifier);
  await poll(env);

  assert.ok(env.linear.writes().includes("LinearAttach") && env.linear.writes().includes("LinearCreate"));
  assert.deepEqual(issue.attachments.find((a) => a.title === `Agenthail ${item.id}`)?.url, `https://agenthail.invalid/ledger/${item.id}`);
  for (const body of env.linear.bodies) {
    for (const secret of [env.ledger.key, "example.com/acme/widgets", encodeURIComponent(env.ledger.key)]) {
      assert.ok(!body.includes(secret), `Linear was sent ${secret}: ${body}`);
    }
  }
});

test("a linked issue deleted in Linear is marked as differing once, is no longer tried, and holds up nothing else", async () => {
  const env = await configured();
  const deleted = env.linear.add("Deleted later");
  const kept = env.linear.add("Kept");
  const gone = env.ledger.add("Deleted later", { labels: ["linear"] });
  const other = env.ledger.add("Kept", { labels: ["linear"] });
  await link(env.deps, "widgets", gone.id, deleted.identifier);
  await link(env.deps, "widgets", other.id, kept.identifier);
  await poll(env);

  env.linear.remove(deleted);
  env.clock.tick();
  env.ledger.note(gone, "worker", "comment", "one more thing");
  env.ledger.refuseNext = (req) => req.action === "comment" && req.itemId === gone.id;
  const refused = await syncProject(env.deps, env.ledger.key, { poll: false });
  assert.match(refused.error ?? "", /the ledger is busy/);
  assert.equal(env.store.link(env.ledger.key, gone.id)!.diverged, "", "a difference the ledger refused was recorded");
  const ledgerOnly = await syncProject(env.deps, env.ledger.key, { poll: false });
  assert.equal(ledgerOnly.error, undefined, "a deleted issue failed the run");
  const reason = "the Linear issue is gone: deleted, or out of this key's reach";
  assert.equal(env.store.link(env.ledger.key, gone.id)!.diverged, reason);
  assert.deepEqual(env.ledger.notes(gone).filter((n) => n.includes("differs")), [`Linear ${deleted.identifier} differs: ${reason}`]);

  env.clock.tick(180);
  env.linear.move(kept, "Backlog");
  env.ledger.note(gone, "worker", "comment", "and another");
  const before = env.store.since(env.ledger.key);
  env.linear.calls.length = 0;
  const polled = await poll(env);
  assert.equal(polled.error, undefined);
  assert.equal(other.state, "parked", "the other link stopped syncing");
  assert.notEqual(env.store.since(env.ledger.key), before, "the poll cursor did not move");
  assert.deepEqual(env.linear.writes(), [], "the deleted issue was tried again");
  const fresh = env.ledger.add("Not linked yet");
  await assert.rejects(link(env.deps, "widgets", fresh.id, deleted.identifier), new RegExp(`no Linear issue ${deleted.identifier} for this key`));
  await assert.rejects(importIssue(env.deps, "widgets", deleted.identifier), new RegExp(`no Linear issue ${deleted.identifier} for this key`));
  assert.equal(env.ledger.notes(gone).filter((n) => n.includes("differs")).length, 1, "the difference was noted again");
});

test("a linked issue in Linear's trash stops syncing, and picks up where it left off once restored", async () => {
  const env = await configured();
  const issue = env.linear.add("Trashed for a while");
  const item = env.ledger.add("Trashed for a while", { labels: ["linear"] });
  await link(env.deps, "widgets", item.id, issue.identifier);
  await poll(env);

  env.clock.tick(180);
  env.linear.trash(issue);
  const trashed = await poll(env);
  assert.equal(trashed.error, undefined);
  assert.equal(env.store.link(env.ledger.key, item.id)!.diverged, "the Linear issue is gone: it is in Linear's trash, and restoring it there resumes the sync");

  env.clock.tick(180);
  env.ledger.note(item, "worker", "comment", "said while it was in the trash");
  item.state = "blocked";
  env.linear.calls.length = 0;
  await poll(env);
  await syncProject(env.deps, env.ledger.key, { poll: false });
  assert.deepEqual(env.linear.writes(), [], "a trashed issue was written to");

  env.clock.tick(180);
  env.linear.restore(issue);
  const restored = await poll(env);
  assert.equal(restored.error, undefined);
  assert.equal(env.store.link(env.ledger.key, item.id)!.diverged, "");
  assert.ok(env.ledger.notes(item).includes(`Linear ${issue.identifier} is back; syncing again`));
  assert.deepEqual(issue.comments.map((c) => c.body), ["said while it was in the trash"]);
  assert.equal(env.linear.stateOf(issue), "Waiting");
});

test("a link whose sync fails reads its issue again next time, while the cursor moves on for the rest", async () => {
  const env = await configured();
  const failing = env.linear.add("Fails once");
  const fine = env.linear.add("Fine");
  const first = env.ledger.add("Fails once", { labels: ["linear"] });
  const second = env.ledger.add("Fine", { labels: ["linear"] });
  await link(env.deps, "widgets", first.id, failing.identifier);
  await link(env.deps, "widgets", second.id, fine.identifier);
  await poll(env);

  env.clock.tick(180);
  env.linear.say(failing, "Ana", "please look");
  env.linear.move(fine, "Backlog");
  env.ledger.refuseNext = (req) => req.action === "comment" && req.itemId === first.id;
  const before = env.store.since(env.ledger.key);
  const failed = await poll(env);
  assert.match(failed.error ?? "", new RegExp(`^${first.id} \\(${failing.identifier}\\): the ledger is busy`));
  assert.equal(second.state, "parked");
  assert.notEqual(env.store.since(env.ledger.key), before, "one link's failure held the cursor for every link");

  env.clock.tick(180);
  const retried = await poll(env);
  assert.equal(retried.error, undefined);
  assert.ok(first.timeline.some((e) => e.text === `Ana on Linear ${failing.identifier}: please look`), "the Linear comment read before the failure was lost");

  env.clock.tick(180);
  env.linear.calls.length = 0;
  await poll(env);
  assert.deepEqual(env.linear.calls, ["LinearPresence"], "a link that synced was read again without a change in Linear");
});

test("an issue Linear archived by itself is still read, and keeps syncing", async () => {
  const env = await configured();
  const issue = env.linear.add("Long done", "Done");
  const item = env.ledger.add("Long done", { labels: ["linear"], state: "done" });
  await link(env.deps, "widgets", item.id, issue.identifier);
  await poll(env);

  env.clock.tick(180);
  env.linear.archive(issue);
  env.clock.tick(180);
  env.linear.say(issue, "Ana", "one more note");
  const result = await poll(env);
  assert.equal(result.error, undefined);
  assert.equal(env.store.link(env.ledger.key, item.id)!.diverged, "");
  assert.ok(item.timeline.some((e) => e.text === `Ana on Linear ${issue.identifier}: one more note`), "an archived issue's comment never arrived");
});

test("deleting a ledger item cancels its issue once with a comment, and restoring it moves the issue back", async () => {
  const env = await configured();
  const issue = env.linear.add("Dropped");
  const item = env.ledger.add("Dropped", { labels: ["linear"], state: "blocked" });
  const quiet = env.linear.add("Not shared");
  const unshared = env.ledger.add("Not shared");
  await link(env.deps, "widgets", item.id, issue.identifier);
  await link(env.deps, "widgets", unshared.id, quiet.identifier);
  await poll(env);
  assert.equal(env.linear.stateOf(issue), "Waiting");

  env.clock.tick(180);
  item.state = "deleted";
  unshared.state = "deleted";
  const deleted = await poll(env);
  assert.equal(deleted.error, undefined);
  assert.equal(env.linear.stateOf(issue), "Canceled");
  assert.ok(env.linear.issues.has(issue.id), "the issue was deleted in Linear");
  assert.deepEqual(issue.comments.map((c) => c.body), [`Agenthail ${item.id} was deleted, so this issue is canceled. Restoring the item moves it back.`]);
  assert.equal(env.store.link(env.ledger.key, item.id)!.diverged, "");
  assert.equal(env.linear.stateOf(quiet), "Todo", "an item that is not shareable moved its issue");

  env.clock.tick(180);
  env.linear.move(issue, "Done");
  env.linear.calls.length = 0;
  const again = await poll(env);
  assert.equal(again.error, undefined);
  assert.deepEqual(env.linear.writes(), [], "a deleted item was synced again");
  assert.equal(item.state, "deleted", "Linear moved a deleted item");
  assert.equal(issue.comments.length, 1);

  env.clock.tick(180);
  item.state = "open";
  const restored = await poll(env);
  assert.equal(restored.error, undefined);
  assert.equal(env.linear.stateOf(issue), "Todo");
  assert.equal(item.state, "open");
});
