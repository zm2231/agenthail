import "./test-home.mjs";
import { dashboardModules } from "./dashboard-modules.mjs";
import assert from "node:assert/strict";

const panel = { innerHTML: "", hidden: true };
const context = {
  $: (selector) => (selector === "#request-panel" ? panel : null),
  escape: (value) => String(value).replace(/[&<>"']/g, (c) => `&#${c.charCodeAt(0)};`),
  displayName: (session) => session.name,
  backgroundWaiting: () => false,
  statusLabel: (status) => status,
};
await dashboardModules(["presence", "requests", "state"], context);

const restartable = { lifecycle: { stop: true, resume: true } };
const session = (runtimeKind, waitingOn, capabilities = {}) => ({ name: "builder", runtimeKind, waitingOn, capabilities });
const approval = { kind: "approval", id: "q" };

assert.equal(context.presenceLabel(session("claude-host", { ...approval, answerable: true }, restartable)), "Waiting on you");
assert.equal(context.presenceLabel(session("claude-cli", approval)), "Waiting in its terminal");
assert.equal(context.presenceLabel({ ...session("claude-host", { ...approval, answerable: true }, restartable), archived: true, status: "busy" }), "Archived", "an archived session left waiting reads as archived");
assert.equal(context.presenceTone({ ...session("claude-host", { ...approval, answerable: true }, restartable), archived: true, status: "busy" }), "idle");
assert.equal(context.presenceLabel({ id: "t", status: "idle", turnState: { state: "waiting_work", reason: "@collab", parked: true }, display: { kind: "idle", label: "Parked on @collab" } }), "Parked on @collab", "a row keeps the daemon's word for its ended turn");
assert.equal(context.presenceLabel(session("codex-desktop", approval)), "Waiting on you");
process.env.TZ = "America/Chicago";
const sleeping = (status) => ({ id: "t", status, turnState: { state: "waiting_work", source: "sleep", reason: "Back after the release", until: "2026-12-14T18:47:00Z" }, display: { kind: "idle", label: "Sleeping until 18:47 UTC · Back after the release" } });
assert.equal(context.presenceLabel(sleeping("idle"), Date.parse("2026-12-14T15:00:00Z")), "Sleeping until 12:47 PM CST · Back after the release", "a sleeping turn reads its time in the viewer's zone");
assert.equal(context.presenceLabel(sleeping("offline"), Date.parse("2026-12-13T15:00:00Z")), "Sleeping until Mon 12:47 PM CST · Back after the release", "a sleeping session that exited still reads as sleeping, with the day when it is not today");
assert.equal(context.presenceLabel(session("claude-host", approval, restartable)), "Prompt out of reach");
assert.equal(context.presenceLabel(session("claude-bg", approval, restartable)), "Prompt out of reach");
assert.equal(context.presenceLabel(session("codex-app-server", approval)), "Waiting on you");
assert.equal(context.presenceLabel(session("claude-cli", { kind: "dialog", id: "d" })), "Dialog open in its terminal");
assert.equal(context.presenceLabel({ ...session("claude-host", { ...approval, answerable: true }, restartable), heldBy: "lead-id", heldByName: "@lead" }), "Waiting on @lead", "a wait its lead holds names the lead");

const resetsAt = "2026-10-22T18:20:00Z";
const limitedLabel = context.presenceLabel({ name: "builder", status: "idle", usageLimit: { resetsAt } });
assert.match(limitedLabel, /^Usage limit, resets /);
assert.ok(limitedLabel.endsWith(new Date(resetsAt).toLocaleTimeString([], { hour: "numeric", minute: "2-digit" })), limitedLabel);
assert.equal(context.presenceLabel({ name: "builder", status: "idle", usageLimit: {} }), "Usage limit reached");
const stopped = context.presenceLabel({ name: "builder", status: "idle", usageLimit: { resetsAt }, limitResume: { state: "waiting", resetsAt } });
assert.match(stopped, /^Usage limit, resets /);
assert.equal(context.presenceLabel({ name: "builder", status: "idle", limitResume: { state: "waiting" } }), "Usage limit reached");

const hosted = context.renderElsewhereWait(session("claude-host", approval, restartable));
assert.match(hosted, /builder is waiting on a prompt Agenthail can&#39;t reach|builder is waiting on a prompt Agenthail can't reach/);
assert.match(hosted, /data-action="session-restart"[^>]*>Stop and resume</);
const terminal = context.renderElsewhereWait(session("claude-cli", approval));
assert.match(terminal, /builder needs your approval/);
assert.match(terminal, /in the session&#39;s terminal|in the session's terminal/);
assert.doesNotMatch(terminal, /session-restart/);
const codex = context.renderElsewhereWait(session("codex-app-server", approval));
assert.match(codex, /builder needs your approval/);
assert.match(codex, /where the session runs/);
assert.doesNotMatch(codex, /session-restart/);

const fetched = [];
const held = { id: "c:question:held:x-1", kind: "question", tool: "AskUserQuestion", alwaysAllow: false, questions: [{ question: "Which color?", header: "Color", multiSelect: false, options: [{ label: "Red", description: "Warm" }] }] };
context.fetch = async (url) => {
  fetched.push(url);
  return { ok: true, json: async () => ({ permissionMode: "", requests: [held] }) };
};
context.app.history = { capabilities: { respond: false }, readOnly: false };
context.app.selected = { name: "builder", id: "c", runtimeKind: "claude-cli", capabilities: { respond: true }, waitingOn: { kind: "question", id: held.id, answerable: true } };
await context.syncRequests();
assert.equal(fetched.length, 1, "a question held after the session opened is read with the live session's capabilities");
assert.match(panel.innerHTML, /Which color\?/, "the held question shows its card");
assert.doesNotMatch(panel.innerHTML, /can&#39;t answer|can't answer/);
assert.doesNotMatch(panel.innerHTML, /data-request-withdraw/, "a current lead's request cannot be withdrawn");

context.app.state = { sessions: [{ id: "new-lead", name: "release-lead" }] };
context.app.requestsKey = "";
const replaced = { ...held, id: "c:question:old:x-2", replacedBy: "new-lead" };
context.fetch = async () => ({ ok: true, json: async () => ({ permissionMode: "", requests: [replaced] }) });
context.app.selected = { ...context.app.selected, waitingOn: { kind: "question", id: replaced.id, answerable: true } };
await context.syncRequests();
assert.match(panel.innerHTML, /From a replaced lead\. release-lead leads this project now/, "a replaced lead's request says who leads now");
assert.match(panel.innerHTML, new RegExp(`data-request-withdraw="${replaced.id}"[^>]*>Withdraw<`), "and offers Withdraw");
assert.match(panel.innerHTML, /Which color\?/, "while it can still be answered");
console.log("dashboard waiting places ok");
