import assert from "node:assert/strict";
import { test } from "node:test";
import { configure, importIssue, link, planInbound, syncProject, unlink } from "../lib/sync.ts";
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
  assert.deepEqual(issue.comments.map((c) => c.body), ["shared now\n\n(sent from Agenthail)"], "a comment made while the item was private went out");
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
  assert.deepEqual(issue.comments.map((c) => c.body), ["from the tracker", "from the ledger\n\n(sent from Agenthail)"]);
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
