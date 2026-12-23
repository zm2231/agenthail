import "./test-home.mjs";
import { dashboardModules } from "./dashboard-modules.mjs";
import assert from "node:assert/strict";
import vm from "node:vm";

const context = {};
await dashboardModules(["overview-counts"], context);
const overviewWorking = vm.runInContext("overviewWorking", context);
const workingNow = vm.runInContext("workingNow", context);

const sessions = [
  { currentReason: "working", queueCount: 2 },
  { currentReason: "working", waitingOn: { kind: "question" }, queueCount: 1 },
  { currentReason: "recent", queueCount: 0 },
];

assert.equal(workingNow(sessions[0]), true);
assert.equal(workingNow(sessions[1]), false, "a session waiting on the person is not working");
assert.equal(workingNow({ ...sessions[0], archived: true }), false, "an archived session left busy is not working");
assert.equal(overviewWorking({ workingFamilies: 4, attentionFamilies: 1 }, sessions), 4, "the daemon's working families are the working number");
assert.equal(overviewWorking(undefined, sessions), 1, "without a summary, sessions waiting on the person are left out");
console.log("dashboard overview ok");
