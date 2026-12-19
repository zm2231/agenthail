import "./test-home.mjs";
import { dashboardModules } from "./dashboard-modules.mjs";
import assert from "node:assert/strict";
import fs from "node:fs";

const elements = new Map();
const context = {
  app: { state: { queue: [], channels: [], history: [], relays: [
    { id: 1, from: "source", to: "target", pattern: "READY", handoff: "goal_completed", active: true, state: "failed", pendingCount: 3, lastError: "lookup <failed>", fireCount: 2 },
    { id: 2, from: "source", to: "other", pattern: ".*", handoff: "turn_finished", active: true, state: "active", pendingCount: 0 },
    { id: 3, from: "source", to: "third", pattern: ".*", handoff: "turn_finished", active: true, paused: true, state: "paused", pendingCount: 4 },
    { id: 4, from: "source", to: "done", pattern: ".*", handoff: "turn_finished", active: false, state: "complete", once: true },
  ] } },
  $: (key) => { if (!elements.has(key)) elements.set(key, {}); return elements.get(key); },
  document: { querySelectorAll: () => [] },
  renderAudit: () => {}, renderSettings: () => {},
  escape: (value) => String(value ?? "").replaceAll("<", "&lt;").replaceAll(">", "&gt;"),
};
await dashboardModules(["operations"], context);
context.renderOperations();
const html = elements.get("#relay-list").innerHTML;
assert.match(html, /Goal completed/);
assert.match(html, /Turn finished/);
assert.match(html, /pending 3/);
assert.match(html, /queued 2/);
assert.match(html, /lookup &lt;failed&gt;/);
assert(!html.includes("lookup <failed>"));
const rows = html.split("</article>");
assert.match(rows[0], /failed · /);
assert.match(rows[1], /active · /);
assert.match(rows[0], /data-network-action="relay-pause" data-relay-id="1"/);
assert.match(rows[2], /paused · /);
assert.match(rows[2], /data-network-action="relay-resume" data-relay-id="3"[^>]*>Resume</);
assert.match(rows[3], /complete · /);
assert(!/relay-pause|relay-resume/.test(rows[3]), "a complete relay has nothing to pause or resume");
assert.equal(context.networkToast("relay-resume", { ok: true, skipped: 1 }), "Relay resumed. Skipped 1 reply its source sent while paused.");
assert.equal(context.networkToast("relay-resume", { ok: true, skipped: 5 }), "Relay resumed. Skipped 5 replies its source sent while paused.");
const form = fs.readFileSync(new URL("../internal/daemon/dashboard/index.html", import.meta.url), "utf8");
assert.match(form, /select name="handoff"/);
assert.match(form, /value="goal_completed"/);
console.log("dashboard relay rendering tests passed");
