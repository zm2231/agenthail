import "./test-home.mjs";
import { dashboardModules } from "./dashboard-modules.mjs";
import assert from "node:assert/strict";

const context = { escape: (value) => String(value).replaceAll("<", "&lt;") };
await dashboardModules(["audit"], context);
context.label = context.auditKindLabel;
context.heading = context.auditHeading;
context.route = context.auditRoute;

assert.equal(context.label("peer_send"), "Peer send");
assert.equal(context.label("transport-accepted"), "Transport accepted");
assert.equal(context.label(""), "Event");
assert.equal(context.route({ source: "claude/builder", target: "claude/builder" }), "claude/builder");
assert.equal(context.route({ source: "codex/lead", target: "claude/builder" }), 'codex/lead <span class="route-arrow">→</span> claude/builder');
assert.equal(context.route({}), "Agenthail");
assert.equal(context.heading({ kind: "delivered", operation: "compact" }), "Delivered · Compact");
assert.equal(context.heading({ kind: "delivered", operation: "message" }), "Delivered");
assert.equal(context.heading({ kind: "peer_send" }), "Peer send");
assert.equal(context.heading({ kind: "sent", evidence: "delivered", message: "ship it" }), "Delivered");
assert.equal(context.heading({ kind: "sent", evidence: "reply_observed", completionId: "turn-1" }), "Answered");
assert.equal(context.heading({ kind: "control-accepted", operation: "steer", evidence: "delivered", message: "run the race tests too" }), "Steered");
assert.equal(context.heading({ kind: "transport-accepted", operation: "steer", evidence: "reply_observed", completionId: "turn-2" }), "Steered · Answered");
assert.equal(context.heading({ kind: "transport-accepted", evidence: "transport_accepted" }), "Transport accepted");
assert.equal(context.heading({ kind: "reply", evidence: "reply_observed", completionId: "turn-1" }), "Reply");
assert.equal(context.heading({ kind: "control-accepted", operation: "steer", error: "lost", evidence: "delivered" }), "Control accepted · Steer");
assert.equal(context.sendState({ kind: "delivered", operation: "steer", evidence: "reply_observed", completionId: "turn-3" }), "Steered · Answered");
console.log("dashboard audit tests passed");
